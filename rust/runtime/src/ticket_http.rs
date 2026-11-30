//! Own the fixture-gated Wave2Go ticket service, parser, and physical repositories.

use super::{
    fixture_https::{Authority, HttpsClient},
    postgres::{Lease, Pool, ReadinessDatabase},
};
use bytes::{BufMut, BytesMut};
use ferry_application::{
    api::{
        ordinary_account_read_application::{
            OrdinaryAccountRead, execute_authorized_ordinary_ticket_read,
        },
        ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
        public_schedule_json::ScheduleWireError,
        ticket_lookup_ids::{TicketLookupUrl, TicketLookupUrlParser},
        ticket_lookup_service::{
            TicketCacheDiagnostic, TicketLookupService, TicketProviderFailure, TicketTaskSpawner,
        },
        tickets::OptionalTicketAuthOutcome,
        wsf_ticket_lookup_adapter::{
            TicketLookupBlockingExecutor, TicketLookupRepositoryEffects,
            WsfTicketTransportLookupEffects,
        },
    },
    contract::{WsfStatus, generated_tickets::Ticket},
    html_document_parse::{
        DocumentError, DocumentLimits, DocumentOptions,
        ingress::{DecodeLimits, HtmlByteSource},
        parse_body,
        publication::{HandleCallbacks, HandleItem, ParserHandle, ParserName},
        storage::{Attribute, DocumentMode, ElementFlags, ElementLimits, QualifiedName, Tree},
    },
    http::{
        application_auth::AuthDecision, ordinary_request_body::BoundOrdinaryApplicationRequest,
    },
    jobs::{
        forecast_public_named_zone::{PublicForecastNamedZones, ReviewedPublicForecastNamedZones},
        wsf_ticket_document_projection::{
            WsfTicketDocumentParser, WsfTicketDocumentProjection,
            WsfTicketDocumentProjectionLimits, WsfTicketLocalDate, WsfTicketLocalDateAuthority,
        },
        wsf_ticket_provider::{
            WsfTicketRequest, WsfTicketResponse, WsfTicketTransport, WsfTicketTransportError,
        },
    },
    persistence::{
        admin_ticket_settings_sql::{
            ADMIN_TICKET_SETTINGS_CREATE_SQL, ADMIN_TICKET_SETTINGS_SELECT_SQL,
            ADMIN_TICKET_SETTINGS_UPDATE_SQL, AdminTicketSettingsCreateBind,
            AdminTicketSettingsSqlTransport, AdminTicketSettingsUpdateBind,
            TICKET_LOOKUP_CONTROL_KEY, TicketLookupControlRow,
        },
        keyed_find_or_create::KeyedReadScope,
        user_ticket_cache_sql::{
            USER_TICKET_DELETE_SQL, USER_TICKET_PRUNE_EMPTY_SQL, USER_TICKET_PRUNE_SQL,
            USER_TICKET_READ_SQL, USER_TICKET_WRITE_SQL, UserTicketBind,
            UserTicketCacheSqlTransport, UserTicketSqlRow,
        },
    },
};
use html5ever::{
    Attribute as NativeAttribute, ParseOpts, QualName, parse_document,
    tendril::{StrTendril, stream::TendrilSink},
    tokenizer::TokenizerOpts,
    tree_builder::{
        AppendNode, AppendText, ElementFlags as NativeFlags, NodeOrText, QuirksMode,
        TreeBuilderOpts, TreeSink,
    },
};
use hyper::Uri;
use rustls::RootCertStore;
use serde_json::{Map, Value};
use std::{
    borrow::Cow,
    error::Error,
    future::Future,
    io,
    net::SocketAddr,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    runtime::Handle,
    task::JoinSet,
    time::{Instant, timeout},
};
use tokio_postgres::{
    Row,
    types::{FromSql, IsNull, ToSql, Type, to_sql_checked},
};

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);
const MAX_WAVE2GO_REDIRECTS: usize = 5;
const PROVIDER_BODY_LIMIT: usize = 10 * 1024 * 1024;
const DOCUMENT_LIMITS: DocumentLimits = DocumentLimits {
    decode: DecodeLimits {
        received_bytes: PROVIDER_BODY_LIMIT,
        text_bytes: PROVIDER_BODY_LIMIT,
    },
    nodes: 200_000,
    retained_text_bytes: PROVIDER_BODY_LIMIT,
    elements: ElementLimits {
        attributes_per_element: 256,
        attributes_total: 500_000,
        bytes: PROVIDER_BODY_LIMIT,
    },
};
const PROJECTION_LIMITS: WsfTicketDocumentProjectionLimits = WsfTicketDocumentProjectionLimits {
    spans: 256,
    value_bytes: 64 * 1024,
};

#[derive(Clone, Copy, Debug)]
enum DatabaseError {
    Projection,
    Unavailable,
    Driver,
}

struct TicketDatabase {
    cache: Arc<Pool>,
    settings: Arc<Pool>,
    diagnostics: [AtomicU64; 2],
}

impl TicketDatabase {
    /// Create isolated bounded pools for account cache and singleton settings effects.
    fn new(database: &ReadinessDatabase) -> Self {
        Self {
            cache: Arc::new(database.pool(3)),
            settings: Arc::new(database.pool(2)),
            diagnostics: [AtomicU64::new(0), AtomicU64::new(0)],
        }
    }

    /// Close idle physical sessions only after retained lookup work has settled.
    async fn close(&self) {
        futures_util::future::join(self.cache.close(), self.settings.close()).await;
    }
}

#[derive(Clone)]
struct Repositories(Arc<TicketDatabase>);

impl TicketLookupUrlParser for Repositories {
    /// Parse only absolute saved-ticket URLs through the runtime's held HTTP URI parser.
    fn parse_ticket_lookup_url(&self, input: &str) -> Option<TicketLookupUrl> {
        let without_fragment = input.split_once('#').map_or(input, |(url, _)| url);
        let uri: Uri = without_fragment.parse().ok()?;
        // saved QR links must retain an absolute origin before path and search extraction
        if uri.scheme().is_none() || uri.authority().is_none() {
            return None;
        }
        Some(TicketLookupUrl {
            pathname: uri.path().to_owned(),
            search: uri
                .query()
                .map_or_else(String::new, |query| format!("?{query}")),
        })
    }
}

impl TicketLookupRepositoryEffects for Repositories {
    type CacheTransport = CacheTransport;
    type SettingsTransport = SettingsTransport;

    /// Sample the same millisecond wall clock used by the installed Sequelize owners.
    fn now_millis(&self) -> i64 {
        now_millis()
    }

    /// Create one subject-scoped cache transport without checking out a connection.
    fn cache_transport(&self) -> Self::CacheTransport {
        CacheTransport(Arc::clone(&self.0.cache))
    }

    /// Create one singleton settings transport without checking out a connection.
    fn settings_transport(&self) -> Self::SettingsTransport {
        SettingsTransport(Arc::clone(&self.0.settings))
    }

    /// Count only the privacy-safe read or write diagnostic category.
    fn cache_diagnostic(&self, diagnostic: TicketCacheDiagnostic) {
        let index = match diagnostic {
            TicketCacheDiagnostic::Read => 0,
            TicketCacheDiagnostic::Write => 1,
        };
        self.0.diagnostics[index].fetch_add(1, Ordering::Relaxed);
    }
}

struct SettingsTransaction {
    lease: Option<Lease>,
    pool: Arc<Pool>,
}

struct SettingsTransport(Arc<Pool>);

impl AdminTicketSettingsSqlTransport for SettingsTransport {
    type Error = DatabaseError;
    type Transaction = SettingsTransaction;

    /// Begin the exact internal find-or-create transaction on one exclusive session.
    async fn begin_control(&mut self) -> Result<Self::Transaction, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout().await.ok_or(DatabaseError::Unavailable)?;
        lease
            .bounded(deadline, lease.client().batch_execute("BEGIN"))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        Ok(SettingsTransaction {
            lease: Some(lease),
            pool: Arc::clone(&self.0),
        })
    }

    /// Read the singleton from the exact inside or conflict-reread scope.
    async fn select_control<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        key: &'static str,
    ) -> Result<Option<TicketLookupControlRow>, Self::Error> {
        // never admit a widened statement or singleton identity
        if sql != ADMIN_TICKET_SETTINGS_SELECT_SQL || key != TICKET_LOOKUP_CONTROL_KEY {
            return Err(DatabaseError::Projection);
        }
        match scope {
            KeyedReadScope::Inside(transaction) => {
                let lease = transaction
                    .lease
                    .as_ref()
                    .ok_or(DatabaseError::Unavailable)?;
                select_control(lease, sql, key).await
            }
            KeyedReadScope::Outside => {
                let lease = self.0.checkout().await.ok_or(DatabaseError::Unavailable)?;
                let row = select_control(&lease, sql, key).await?;
                self.0.release(lease);
                Ok(row)
            }
        }
    }

    /// Sample the model clock only on the absent singleton branch.
    fn sample_create_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Insert the source default and return only a real PostgreSQL row.
    async fn insert_control<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        key: &'static str,
        bind: AdminTicketSettingsCreateBind,
    ) -> Result<Option<TicketLookupControlRow>, Self::Error> {
        // preserve the generated statement and singleton key exactly
        if sql != ADMIN_TICKET_SETTINGS_CREATE_SQL || key != TICKET_LOOKUP_CONTROL_KEY {
            return Err(DatabaseError::Projection);
        }
        let time = system_time(bind.created_updated_at_millis)?;
        let lease = transaction
            .lease
            .as_ref()
            .ok_or(DatabaseError::Unavailable)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let row = lease
            .bounded(
                deadline,
                lease
                    .client()
                    .query_opt(sql, &[&key, &"identified-contact", &time]),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        row.map(control_row).transpose()
    }

    /// Commit the source's finally transaction and recycle only a confirmed session.
    async fn commit_control(
        &mut self,
        mut transaction: Self::Transaction,
    ) -> Result<(), Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = transaction.lease.take().ok_or(DatabaseError::Unavailable)?;
        lease
            .bounded(deadline, lease.client().batch_execute("COMMIT"))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        transaction.pool.release(lease);
        Ok(())
    }

    /// Sample the model clock only for a dirty admin settings write.
    fn sample_update_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Persist only the selected generated profile on the singleton row.
    async fn update_control(
        &mut self,
        sql: &'static str,
        key: &'static str,
        bind: AdminTicketSettingsUpdateBind,
    ) -> Result<(), Self::Error> {
        // reject unrelated mutations before opening a connection
        if sql != ADMIN_TICKET_SETTINGS_UPDATE_SQL || key != TICKET_LOOKUP_CONTROL_KEY {
            return Err(DatabaseError::Projection);
        }
        let time = system_time(bind.updated_at_millis)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout().await.ok_or(DatabaseError::Unavailable)?;
        lease
            .bounded(
                deadline,
                lease
                    .client()
                    .execute(sql, &[&bind.profile.as_str(), &time, &key]),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        self.0.release(lease);
        Ok(())
    }
}

/// Execute one exact singleton read on an already-owned connection.
async fn select_control(
    lease: &Lease,
    sql: &'static str,
    key: &'static str,
) -> Result<Option<TicketLookupControlRow>, DatabaseError> {
    let deadline = Instant::now() + OPERATION_LIMIT;
    lease
        .bounded(deadline, lease.client().query_opt(sql, &[&key]))
        .await
        .map_err(|_| DatabaseError::Driver)?
        .map(control_row)
        .transpose()
}

/// Project only the two source fields consumed by ticket lookup settings.
fn control_row(row: Row) -> Result<TicketLookupControlRow, DatabaseError> {
    Ok(TicketLookupControlRow {
        key: row.try_get(0).map_err(|_| DatabaseError::Projection)?,
        user_agent_profile: row.try_get(1).map_err(|_| DatabaseError::Projection)?,
    })
}

struct CacheTransport(Arc<Pool>);

impl UserTicketCacheSqlTransport for CacheTransport {
    type Error = DatabaseError;

    /// Sample one source-compatible model clock in milliseconds.
    fn now_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Read only one exact subject and ticket pair from PostgreSQL.
    async fn select<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [UserTicketBind<'a>],
    ) -> Result<Option<UserTicketSqlRow>, Self::Error> {
        let [
            UserTicketBind::Text(subject),
            UserTicketBind::Text(ticket_id),
        ] = binds
        else {
            return Err(DatabaseError::Projection);
        };
        // reject every unscoped or reordered cache query
        if sql != USER_TICKET_READ_SQL {
            return Err(DatabaseError::Projection);
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout().await.ok_or(DatabaseError::Unavailable)?;
        let row = lease
            .bounded(
                deadline,
                lease.client().query_opt(sql, &[subject, ticket_id]),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        self.0.release(lease);
        row.map(user_ticket_row).transpose()
    }

    /// Execute only the generated write and subject-scoped deletion statements.
    async fn execute<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [UserTicketBind<'a>],
    ) -> Result<(), Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout().await.ok_or(DatabaseError::Unavailable)?;
        match (sql, binds) {
            (
                USER_TICKET_WRITE_SQL,
                [
                    UserTicketBind::TimestampMillis(source),
                    UserTicketBind::Text(subject),
                    UserTicketBind::TicketJson(ticket),
                    UserTicketBind::Text(ticket_id),
                    UserTicketBind::TimestampMillis(created),
                    UserTicketBind::TimestampMillis(updated),
                ],
            ) => {
                let source = system_time(*source)?;
                let created = system_time(*created)?;
                let updated = system_time(*updated)?;
                let ticket = Jsonb(ticket_value(ticket)?);
                lease
                    .bounded(
                        deadline,
                        lease.client().query_one(
                            sql,
                            &[&source, subject, &ticket, ticket_id, &created, &updated],
                        ),
                    )
                    .await
                    .map_err(|_| DatabaseError::Driver)?;
            }
            (
                USER_TICKET_DELETE_SQL,
                [
                    UserTicketBind::Text(subject),
                    UserTicketBind::Text(ticket_id),
                ],
            ) => {
                lease
                    .bounded(deadline, lease.client().execute(sql, &[subject, ticket_id]))
                    .await
                    .map_err(|_| DatabaseError::Driver)?;
            }
            (USER_TICKET_PRUNE_EMPTY_SQL, [UserTicketBind::Text(subject)]) => {
                lease
                    .bounded(deadline, lease.client().execute(sql, &[subject]))
                    .await
                    .map_err(|_| DatabaseError::Driver)?;
            }
            (
                USER_TICKET_PRUNE_SQL,
                [
                    UserTicketBind::Text(subject),
                    UserTicketBind::TextArray(ticket_ids),
                ],
            ) => {
                lease
                    .bounded(
                        deadline,
                        lease.client().execute(sql, &[subject, ticket_ids]),
                    )
                    .await
                    .map_err(|_| DatabaseError::Driver)?;
            }
            _ => return Err(DatabaseError::Projection),
        }
        self.0.release(lease);
        Ok(())
    }
}

/// Decode one exact UserTicket row without accepting incoherent JSON shapes.
fn user_ticket_row(row: Row) -> Result<UserTicketSqlRow, DatabaseError> {
    let source: SystemTime = row.try_get(0).map_err(|_| DatabaseError::Projection)?;
    let ticket: Jsonb = row.try_get(2).map_err(|_| DatabaseError::Projection)?;
    Ok(UserTicketSqlRow {
        source_updated_at_millis: millis(source)?,
        subject: row.try_get(1).map_err(|_| DatabaseError::Projection)?,
        ticket_data: ticket_from_value(&ticket.0)?,
        ticket_id: row.try_get(3).map_err(|_| DatabaseError::Projection)?,
    })
}

#[derive(Clone)]
struct Wave2GoTransport {
    client: HttpsClient,
    runtime: Handle,
}

impl WsfTicketTransport for Wave2GoTransport {
    /// Execute one typed request against the transport's already-sealed Wave2Go authority.
    fn request(
        &mut self,
        request: WsfTicketRequest,
    ) -> Result<WsfTicketResponse, WsfTicketTransportError> {
        let absolute: Uri = request
            .url()
            .parse()
            .map_err(|_| WsfTicketTransportError::RequestFailed)?;
        // the application provider alone may supply the canonical Wave2Go authority
        if absolute.scheme_str() != Some("https")
            || absolute.authority().map(|value| value.as_str()) != Some("wave2go.wsdot.com")
            || !request.follows_redirects()
        {
            return Err(WsfTicketTransportError::RequestFailed);
        }
        let target: Uri = absolute
            .path_and_query()
            .map(|value| value.as_str())
            .ok_or(WsfTicketTransportError::RequestFailed)?
            .parse()
            .map_err(|_| WsfTicketTransportError::RequestFailed)?;
        let deadline = Instant::now() + Duration::from_secs(u64::from(request.timeout_seconds()));
        let response = self
            .runtime
            .block_on(send_wave2go(&self.client, target, &request, deadline))
            .map_err(|_| WsfTicketTransportError::RequestFailed)?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .get_all("set-cookie")
            .iter()
            .map(|value| {
                value
                    .to_str()
                    .map(|value| format!("set-cookie: {value}\r\n"))
                    .map_err(|_| WsfTicketTransportError::RequestFailed)
            })
            .collect::<Result<String, _>>()?;
        let body = self
            .runtime
            .block_on(response.body(PROVIDER_BODY_LIMIT, deadline))
            .map_err(|_| WsfTicketTransportError::RequestFailed)?;
        Ok(WsfTicketResponse {
            body: String::from_utf8_lossy(&body).into_owned(),
            headers,
            status,
        })
    }
}

/// Follow only a finite chain of same-origin HTTPS Wave2Go redirects.
async fn send_wave2go(
    client: &HttpsClient,
    mut target: Uri,
    request: &WsfTicketRequest,
    deadline: Instant,
) -> Result<super::fixture_https::HttpsResponse, ()> {
    for hop in 0..=MAX_WAVE2GO_REDIRECTS {
        // the first target alone comes from the typed provider request constructor
        let response = if hop == 0 {
            client
                .get_wave2go(
                    target.clone(),
                    request.accept(),
                    request.accept_language(),
                    request.user_agent(),
                    request.cookie(),
                    request.referer(),
                    deadline,
                )
                .await
        } else {
            client
                .get_wave2go_redirect(
                    target.clone(),
                    request.accept(),
                    request.accept_language(),
                    request.user_agent(),
                    request.cookie(),
                    request.referer(),
                    deadline,
                )
                .await
        }
        .map_err(|_| ())?;
        // every non-redirect result remains owned by the caller for bounded body reading
        if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            return Ok(response);
        }
        // the finite last hop may not grant one more network effect
        if hop == MAX_WAVE2GO_REDIRECTS {
            return Err(());
        }
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .ok_or(())?;
        target = same_origin_redirect(&target, location)?;
    }
    Err(())
}

/// Resolve one absolute, root-relative, or path-relative location without changing authority.
fn same_origin_redirect(current: &Uri, location: &str) -> Result<Uri, ()> {
    // fragments and control characters are never sent to an HTTP origin
    if location.is_empty()
        || location.len() > 8 * 1024
        || location.contains('#')
        || location.contains('\\')
        || location.bytes().any(|byte| byte.is_ascii_control())
    {
        return Err(());
    }
    // an absolute redirect must preserve the exact verified Wave2Go HTTPS authority
    if location.contains("://") {
        let parsed: Uri = location.parse().map_err(|_| ())?;
        if parsed.scheme_str() != Some("https")
            || parsed.authority().map(|value| value.as_str()) != Some("wave2go.wsdot.com")
        {
            return Err(());
        }
        return parsed
            .path_and_query()
            .map(|value| value.as_str().parse())
            .ok_or(())?
            .map_err(|_| ());
    }
    // root-relative redirects already have a complete origin-form target
    if location.starts_with('/') {
        // a network-path reference could substitute an authority
        if location.starts_with("//") {
            return Err(());
        }
        return location.parse().map_err(|_| ());
    }
    // any remaining colon before a path separator is an unsupported URI scheme
    if location
        .split('/')
        .next()
        .is_some_and(|first| first.contains(':'))
    {
        return Err(());
    }
    let (relative_path, query) = location
        .split_once('?')
        .map_or((location, None), |(path, query)| (path, Some(query)));
    // a query-only reference keeps the current resource while a path starts at its directory
    let base = if relative_path.is_empty() {
        current.path()
    } else {
        current
            .path()
            .rsplit_once('/')
            .map_or("", |(parent, _)| parent)
    };
    let mut segments = base
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>();
    // remove only literal dot segments while refusing traversal above the authority root
    for segment in relative_path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop().ok_or(())?;
            }
            segment => segments.push(segment),
        }
    }
    let mut resolved = format!("/{}", segments.join("/"));
    // retain a nonempty query exactly after its path has been resolved
    if let Some(query) = query {
        resolved.push('?');
        resolved.push_str(query);
    }
    resolved.parse().map_err(|_| ())
}

#[derive(Clone, Copy)]
struct BlockingExecutor;

impl TicketLookupBlockingExecutor for BlockingExecutor {
    /// Keep parser and provider custody off every asynchronous request worker.
    fn execute<F>(
        &self,
        task: F,
    ) -> impl Future<Output = Result<Option<Ticket>, TicketProviderFailure>> + Send
    where
        F: FnOnce() -> Result<Option<Ticket>, TicketProviderFailure> + Send + 'static,
    {
        async move {
            tokio::task::spawn_blocking(task)
                .await
                .unwrap_or(Err(TicketProviderFailure::Other))
        }
    }
}

#[derive(Clone)]
struct TicketTasks(Arc<Mutex<Option<JoinSet<()>>>>);

impl TicketTasks {
    /// Construct one retained task registry shared by the service and shutdown owner.
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Some(JoinSet::new()))))
    }

    /// Stop admission and drain all already-owned lookup workers under one bound.
    async fn close(&self) {
        let tasks = self.0.lock().expect("ticket tasks").take();
        // an already closed registry has no remaining task custody
        let Some(mut tasks) = tasks else { return };
        let settled = timeout(Duration::from_secs(25), async {
            // join every task so no provider or SQL effect outlives its database pools
            while tasks.join_next().await.is_some() {}
        })
        .await;
        // an unresponsive provider is aborted before physical repositories close
        if settled.is_err() {
            tasks.shutdown().await;
        }
    }
}

impl TicketTaskSpawner for TicketTasks {
    /// Retain each service or FIFO worker until its terminal result.
    fn spawn_ticket_task(&self, task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {
        let mut tasks = self.0.lock().expect("ticket tasks");
        // reject admission after shutdown and reap completed handles opportunistically
        if let Some(tasks) = tasks.as_mut() {
            while tasks.try_join_next().is_some() {}
            tasks.spawn(task);
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CandidateError {
    DecodedLimitOutsideTendrilRange,
    Document(DocumentError),
}

#[derive(Clone, Copy)]
struct HtmlParser;

impl WsfTicketDocumentParser for HtmlParser {
    type Error = CandidateError;

    /// Parse one already-decoded Wave2Go response with the reviewed native sink.
    fn parse_ticket_document(&mut self, html: &str) -> Result<Tree, Self::Error> {
        parse_wsf_document(
            html.as_bytes(),
            HtmlByteSource::Wave2GoStdout,
            DOCUMENT_LIMITS,
        )
    }
}

#[derive(Clone, Copy)]
struct PacificDate;

impl WsfTicketLocalDateAuthority for PacificDate {
    type Error = ();

    /// Resolve one valid source date at reviewed Pacific local midnight.
    fn local_midnight_millis(&mut self, date: WsfTicketLocalDate) -> Result<f64, Self::Error> {
        let wall = days_from_civil(date.year, date.month, date.day)
            .checked_mul(86_400_000)
            .ok_or(())?;
        let first = pacific_offset(wall)?;
        let candidate = wall.checked_sub(i64::from(first) * 1_000).ok_or(())?;
        let offset = pacific_offset(candidate)?;
        let resolved = wall.checked_sub(i64::from(offset) * 1_000).ok_or(())?;
        // a changing final offset would make the local midnight ambiguous
        if pacific_offset(resolved)? != offset {
            return Err(());
        }
        Ok(resolved as f64)
    }
}

/// Read one reviewed Pacific offset without consulting ambient process timezone state.
fn pacific_offset(millis: i64) -> Result<i32, ()> {
    ReviewedPublicForecastNamedZones
        .offset_seconds("America/Los_Angeles", millis)
        .ok()
        .flatten()
        .ok_or(())
}

/// Convert one validated proleptic Gregorian date to Unix epoch days.
fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let adjusted_year = year - i32::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    let shifted_month = i32::from(month) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + i32::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    i64::from(era * 146_097 + day_of_era - 719_468)
}

#[derive(Clone)]
struct NativeName(QualName);

type HandleRef<'pass> = ParserHandle<'pass, NativeName>;

struct Sink<'pass> {
    nodes: HandleCallbacks<'pass, NativeName>,
}

/// Feed one native node or text item into a synchronous private storage callback.
fn with_item<'pass>(
    item: NodeOrText<HandleRef<'pass>>,
    use_item: impl FnOnce(HandleItem<'_, 'pass, NativeName>),
) {
    match item {
        AppendNode(node) => use_item(HandleItem::Node(&node)),
        AppendText(text) => use_item(HandleItem::Text(&text)),
    }
}

impl ParserName for NativeName {
    /// Borrow the native immutable name only for the current storage callback.
    fn qualified(&self) -> QualifiedName<'_> {
        QualifiedName {
            prefix: self.0.prefix.as_deref(),
            namespace: &self.0.ns,
            local: &self.0.local,
        }
    }
}

impl<'pass> TreeSink for Sink<'pass> {
    type Handle = HandleRef<'pass>;
    type Output = ();
    type ElemName<'a>
        = &'a QualName
    where
        Self: 'a;

    /// Publish only through the outer private parse pass.
    fn finish(self) -> Self::Output {}

    /// Account for parse diagnostics without retaining their text.
    fn parse_error(&self, _message: Cow<'static, str>) {
        self.nodes.record_parse_error();
    }

    /// Reuse the private pass's fixed document root.
    fn get_document(&self) -> Self::Handle {
        self.nodes.document()
    }

    /// Borrow one element name through its shared handle lifetime.
    fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> Self::ElemName<'a> {
        &self.nodes.elem_name(target).0
    }

    /// Admit native attributes and every parser element flag together.
    fn create_element(
        &self,
        name: QualName,
        attrs: Vec<NativeAttribute>,
        flags: NativeFlags,
    ) -> Self::Handle {
        let attrs = attrs
            .iter()
            .map(|attribute| Attribute {
                name: QualifiedName {
                    prefix: attribute.name.prefix.as_deref(),
                    namespace: &attribute.name.ns,
                    local: &attribute.name.local,
                },
                value: &attribute.value,
            })
            .collect::<Vec<_>>();
        self.nodes.create_element(
            NativeName(name),
            &attrs,
            ElementFlags {
                template: flags.template,
                mathml_annotation_xml_integration_point: flags
                    .mathml_annotation_xml_integration_point,
                had_duplicate_attributes: flags.had_duplicate_attributes,
            },
        )
    }

    /// Retain only an opaque comment's tree position.
    fn create_comment(&self, _text: StrTendril) -> Self::Handle {
        self.nodes.create_leaf()
    }

    /// Retain only an opaque processing instruction's tree position.
    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> Self::Handle {
        self.nodes.create_leaf()
    }

    /// Append in native order and delegate text coalescing to storage.
    fn append(&self, parent: &Self::Handle, child: NodeOrText<Self::Handle>) {
        with_item(child, |item| self.nodes.append(parent, item));
    }

    /// Preserve the parser's explicit foster-parent alternatives.
    fn append_based_on_parent_node(
        &self,
        element: &Self::Handle,
        previous: &Self::Handle,
        child: NodeOrText<Self::Handle>,
    ) {
        with_item(child, |item| {
            self.nodes
                .append_based_on_parent_node(element, previous, item)
        });
    }

    /// Retain doctype presence without storing its payload.
    fn append_doctype_to_document(
        &self,
        _name: StrTendril,
        _public: StrTendril,
        _system: StrTendril,
    ) {
        self.nodes.append_doctype_to_document();
    }

    /// Preserve separate template contents from ordinary element children.
    fn get_template_contents(&self, target: &Self::Handle) -> Self::Handle {
        self.nodes.template_contents(target)
    }

    /// Compare stable slot identity rather than names or native addresses.
    fn same_node(&self, left: &Self::Handle, right: &Self::Handle) -> bool {
        self.nodes.same_node(left, right)
    }

    /// Record the actual tree-builder mode independently of selectors.
    fn set_quirks_mode(&self, mode: QuirksMode) {
        let mode = match mode {
            QuirksMode::NoQuirks => DocumentMode::NoQuirks,
            QuirksMode::LimitedQuirks => DocumentMode::LimitedQuirks,
            QuirksMode::Quirks => DocumentMode::Quirks,
        };
        self.nodes.set_quirks_mode(mode);
    }

    /// Insert at the current sibling position even for a moving linked node.
    fn append_before_sibling(&self, sibling: &Self::Handle, child: NodeOrText<Self::Handle>) {
        with_item(child, |item| self.nodes.insert_before(sibling, item));
    }

    /// Merge only absent native attributes under the storage limits.
    fn add_attrs_if_missing(&self, target: &Self::Handle, attrs: Vec<NativeAttribute>) {
        let attrs = attrs
            .iter()
            .map(|attribute| Attribute {
                name: QualifiedName {
                    prefix: attribute.name.prefix.as_deref(),
                    namespace: &attribute.name.ns,
                    local: &attribute.name.local,
                },
                value: &attribute.value,
            })
            .collect::<Vec<_>>();
        self.nodes.add_attrs_if_missing(target, &attrs);
    }

    /// Unlink without invalidating other live parser handles.
    fn remove_from_parent(&self, target: &Self::Handle) {
        self.nodes.detach(target);
    }

    /// Preserve the original child chain and destination order.
    fn reparent_children(&self, node: &Self::Handle, new_parent: &Self::Handle) {
        self.nodes.reparent_children(node, new_parent);
    }

    /// Preserve the native MathML integration flag used by tree building.
    fn is_mathml_annotation_xml_integration_point(&self, target: &Self::Handle) -> bool {
        self.nodes
            .element_flags(target)
            .mathml_annotation_xml_integration_point
    }

    /// Match pinned parse5 behavior by refusing declarative shadow roots.
    fn allow_declarative_shadow_roots(&self, _parent: &Self::Handle) -> bool {
        false
    }
}

/// Run construction, Unicode feed, and EOF inside one private publication pass.
fn parse_wsf_document(
    bytes: &[u8],
    source: HtmlByteSource,
    limits: DocumentLimits,
) -> Result<Tree, CandidateError> {
    // tendril grows within a u32 power-of-two capacity bound
    if u32::try_from(limits.decode.text_bytes)
        .ok()
        .and_then(u32::checked_next_power_of_two)
        .is_none()
    {
        return Err(CandidateError::DecodedLimitOutsideTendrilRange);
    }
    parse_body(bytes, source, limits, |pass, text, options| {
        parse_document(
            Sink {
                nodes: pass.handles(),
            },
            native_options(options),
        )
        .one(text);
    })
    .map_err(CandidateError::Document)
}

/// Project the exact reviewed document policy instead of tokenizer defaults.
fn native_options(options: DocumentOptions) -> ParseOpts {
    ParseOpts {
        tokenizer: TokenizerOpts {
            exact_errors: options.exact_errors,
            discard_bom: options.discard_bom,
            ..TokenizerOpts::default()
        },
        tree_builder: TreeBuilderOpts {
            exact_errors: options.exact_errors,
            scripting_enabled: options.scripting_enabled,
            iframe_srcdoc: options.iframe_srcdoc,
            drop_doctype: options.drop_doctype,
            quirks_mode: match options.initial_quirks_mode {
                DocumentMode::NoQuirks => QuirksMode::NoQuirks,
                DocumentMode::LimitedQuirks => QuirksMode::LimitedQuirks,
                DocumentMode::Quirks => QuirksMode::Quirks,
            },
        },
    }
}

type Projection = WsfTicketDocumentProjection<HtmlParser, PacificDate>;
type LookupEffects =
    WsfTicketTransportLookupEffects<Repositories, Wave2GoTransport, Projection, BlockingExecutor>;
type LookupService = TicketLookupService<LookupEffects, TicketTasks>;

pub(super) struct TicketHttp {
    database: Arc<TicketDatabase>,
    lookup: Arc<LookupService>,
    tasks: TicketTasks,
}

impl TicketHttp {
    /// Construct the dormant production reader with system trust and the fixed Wave2Go authority.
    pub(super) fn production(
        database: &ReadinessDatabase,
        roots: RootCertStore,
        runtime: &Handle,
    ) -> io::Result<Self> {
        let client = HttpsClient::production_wave2go(roots)
            .map_err(|_| io::Error::other("invalid Wave2Go production transport"))?;
        Ok(Self::from_client(database, client, runtime))
    }

    /// Construct only the case-local marked TLS fixture; production remains capability-closed.
    pub(super) fn fixture(
        database: &ReadinessDatabase,
        endpoint: SocketAddr,
        roots: RootCertStore,
        runtime: &Handle,
    ) -> io::Result<Self> {
        database.require_fixture()?;
        let client = HttpsClient::new(endpoint, roots, Authority::Wave2Go)
            .map_err(|_| io::Error::other("invalid Wave2Go fixture transport"))?;
        Ok(Self::from_client(database, client, runtime))
    }

    /// Share the exact SQL, projection, task-custody, and request path across sealed transports.
    fn from_client(database: &ReadinessDatabase, client: HttpsClient, runtime: &Handle) -> Self {
        let database = Arc::new(TicketDatabase::new(database));
        let tasks = TicketTasks::new();
        let effects = WsfTicketTransportLookupEffects::new(
            Repositories(Arc::clone(&database)),
            Wave2GoTransport {
                client,
                runtime: runtime.clone(),
            },
            WsfTicketDocumentProjection::new(HtmlParser, PacificDate, PROJECTION_LIMITS),
            BlockingExecutor,
        );
        Self {
            database,
            lookup: Arc::new(TicketLookupService::new(effects, tasks.clone())),
            tasks,
        }
    }

    /// Execute one canonical GET or HEAD after the runtime settles optional authentication.
    pub(super) async fn read<'request, T>(
        &self,
        request: BoundOrdinaryApplicationRequest<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        auth: AuthDecision<'request>,
        status: impl Fn() -> WsfStatus,
    ) -> Result<OrdinaryAccountRead<'request, T>, ScheduleWireError> {
        let auth = match auth {
            AuthDecision::Anonymous => OptionalTicketAuthOutcome::Anonymous,
            AuthDecision::Unauthorized => OptionalTicketAuthOutcome::Revoked,
            AuthDecision::User(user) => OptionalTicketAuthOutcome::Authenticated {
                subject: user.into_subject(),
            },
        };
        execute_authorized_ordinary_ticket_read(request, environment, auth, status, &self.lookup)
            .await
    }

    /// Drain retained lookups before closing their PostgreSQL pools.
    pub(super) async fn close(&self) {
        self.tasks.close().await;
        self.database.close().await;
    }
}

/// Return a source-compatible wall-clock millisecond value.
fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}

/// Convert a nonnegative ECMAScript model timestamp to PostgreSQL time.
fn system_time(millis: i64) -> Result<SystemTime, DatabaseError> {
    UNIX_EPOCH
        .checked_add(Duration::from_millis(
            u64::try_from(millis).map_err(|_| DatabaseError::Projection)?,
        ))
        .ok_or(DatabaseError::Projection)
}

/// Convert PostgreSQL time to an exact nonnegative millisecond model value.
fn millis(time: SystemTime) -> Result<i64, DatabaseError> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .ok_or(DatabaseError::Projection)
}

/// Encode one complete ticket into the installed camel-case JSONB contract.
fn ticket_value(ticket: &Ticket) -> Result<Value, DatabaseError> {
    let mut object = Map::new();
    object.insert(
        "description".into(),
        Value::String(ticket.description.clone()),
    );
    // omitted optional dates retain JSON.stringify's undefined behavior
    if let Some(value) = ticket.expiration_date {
        object.insert("expirationDate".into(), number(value)?);
    }
    object.insert("id".into(), Value::String(ticket.id.clone()));
    object.insert("name".into(), Value::String(ticket.name.clone()));
    object.insert("plu".into(), Value::String(ticket.plu.clone()));
    object.insert("price".into(), Value::String(ticket.price.clone()));
    object.insert("status".into(), Value::String(ticket.status.clone()));
    object.insert("usesRemaining".into(), number(ticket.uses_remaining)?);
    // preserve absent, explicit null, and finite source timestamps separately
    if let Some(source) = ticket.source_updated_at {
        object.insert(
            "sourceUpdatedAt".into(),
            match source {
                Some(value) => number(value)?,
                None => Value::Null,
            },
        );
    }
    Ok(Value::Object(object))
}

/// Decode one complete stored ticket without coercing malformed JSONB fields.
fn ticket_from_value(value: &Value) -> Result<Ticket, DatabaseError> {
    let object = value.as_object().ok_or(DatabaseError::Projection)?;
    let expiration_date = optional_number(object, "expirationDate")?.flatten();
    let source_updated_at = match object.get("sourceUpdatedAt") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(value) => Some(Some(
            value
                .as_f64()
                .filter(|value| value.is_finite())
                .ok_or(DatabaseError::Projection)?,
        )),
    };
    Ok(Ticket {
        description: required_text(object, "description")?,
        expiration_date,
        id: required_text(object, "id")?,
        name: required_text(object, "name")?,
        plu: required_text(object, "plu")?,
        price: required_text(object, "price")?,
        status: required_text(object, "status")?,
        uses_remaining: required_number(object, "usesRemaining")?,
        source_updated_at,
    })
}

/// Encode only finite JSON numbers accepted by the ticket wire contract.
fn number(value: f64) -> Result<Value, DatabaseError> {
    serde_json::Number::from_f64(value)
        .map(Value::Number)
        .ok_or(DatabaseError::Projection)
}

/// Read one required string without numeric or null coercion.
fn required_text(object: &Map<String, Value>, key: &str) -> Result<String, DatabaseError> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or(DatabaseError::Projection)
}

/// Read one required finite number without string coercion.
fn required_number(object: &Map<String, Value>, key: &str) -> Result<f64, DatabaseError> {
    object
        .get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .ok_or(DatabaseError::Projection)
}

/// Preserve a missing optional number separately from an invalid present value.
fn optional_number(
    object: &Map<String, Value>,
    key: &str,
) -> Result<Option<Option<f64>>, DatabaseError> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(value) => value
            .as_f64()
            .filter(|value| value.is_finite())
            .map(|value| Some(Some(value)))
            .ok_or(DatabaseError::Projection),
    }
}

#[derive(Debug)]
struct Jsonb(Value);

impl ToSql for Jsonb {
    /// Encode PostgreSQL's binary JSONB version byte followed by canonical JSON text.
    fn to_sql(
        &self,
        _kind: &Type,
        output: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        output.put_u8(1);
        serde_json::to_writer((&mut *output).writer(), &self.0)?;
        Ok(IsNull::No)
    }

    /// Admit only PostgreSQL JSONB bindings.
    fn accepts(kind: &Type) -> bool {
        *kind == Type::JSONB
    }
    to_sql_checked!();
}

impl<'a> FromSql<'a> for Jsonb {
    /// Decode only PostgreSQL's supported binary JSONB representation.
    fn from_sql(_kind: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        let Some((&1, json)) = raw.split_first() else {
            return Err("unsupported JSONB representation".into());
        };
        Ok(Self(serde_json::from_slice(json)?))
    }

    /// Admit only PostgreSQL JSONB columns.
    fn accepts(kind: &Type) -> bool {
        *kind == Type::JSONB
    }
}
