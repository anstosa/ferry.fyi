//! Own reusable physical PostgreSQL transport for the runtime.

use std::{
    future::Future,
    io,
    net::IpAddr,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Mutex, OwnedSemaphorePermit, Semaphore},
    task::JoinHandle,
    time::{Instant, timeout, timeout_at},
};
use tokio_postgres::{Client, Config, NoTls, SimpleQueryMessage, config::Host};
use tokio_postgres_rustls::MakeRustlsConnect;

pub(super) struct ReadinessDatabase {
    pub(super) config: Arc<LocalConnect>,
    idle: Mutex<Option<Session>>,
}

pub(super) struct LocalConnect {
    dsn: Config,
    tls: Option<MakeRustlsConnect>,
    provenance: DatabaseProvenance,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum DatabaseProvenance {
    Local,
    Production,
}

pub(super) struct Session {
    client: Option<Client>,
    driver: Option<JoinHandle<()>>,
}

impl Session {
    /// Retain the driver alongside its client, never a detached background connection.
    pub(super) async fn connect(config: &LocalConnect) -> Option<Self> {
        match &config.tls {
            Some(tls) => {
                let (client, connection) = config.dsn.connect(tls.clone()).await.ok()?;
                Some(Self::start(client, connection))
            }
            None => {
                let (client, connection) = config.dsn.connect(NoTls).await.ok()?;
                Some(Self::start(client, connection))
            }
        }
    }

    /// Keep transport-specific futures behind one session custody type.
    fn start(
        client: Client,
        connection: impl Future<Output = Result<(), tokio_postgres::Error>> + Send + 'static,
    ) -> Self {
        let driver = tokio::spawn(async move {
            // do not expose driver diagnostics or connection configuration
            let _ = connection.await;
        });
        Self {
            client: Some(client),
            driver: Some(driver),
        }
    }

    /// Observe closure before checking an idle connection out again.
    fn is_closed(&self) -> bool {
        self.client.as_ref().is_none_or(Client::is_closed)
    }

    /// Lend a client from its exact checked-out session.
    pub(super) fn client(&self) -> &Client {
        self.client
            .as_ref()
            .expect("checked-out PostgreSQL session")
    }

    /// Run the same read-only readiness SQL as the Node server.
    async fn probe(&self) -> bool {
        let Some(client) = &self.client else {
            return false;
        };
        let Ok(messages) = client.simple_query("SELECT 1").await else {
            return false;
        };
        // require both the expected scalar and a successful command boundary
        matches!(&messages[..],
            [SimpleQueryMessage::RowDescription(_), SimpleQueryMessage::Row(row), SimpleQueryMessage::CommandComplete(1)]
                if row.len() == 1 && row.get(0) == Some("1"))
    }

    /// Release the client and allow the driver to send PostgreSQL Terminate.
    pub(super) async fn close(mut self) {
        self.client.take();
        // reap the driver even when the peer refuses to close
        if let Some(driver) = self.driver.as_mut()
            && timeout(Duration::from_millis(250), &mut *driver)
                .await
                .is_err()
        {
            driver.abort();
            let _ = driver.await;
        }
        self.driver.take();
    }
}

impl Drop for Session {
    /// Discard the entire session when a query fails or its future is canceled.
    fn drop(&mut self) {
        // a checked-out connection cannot return after an unfinished operation
        if let Some(driver) = &self.driver {
            driver.abort();
        }
    }
}

impl ReadinessDatabase {
    /// Require local provenance and the dedicated name before write-bearing fixture commands.
    pub(super) fn require_fixture(&self) -> io::Result<()> {
        // a production database named fixture is never disposable provenance
        if self.config.provenance == DatabaseProvenance::Local
            && self.config.dsn.get_dbname() == Some("fixture")
        {
            Ok(())
        } else {
            Err(io::Error::other("expected a disposable fixture database"))
        }
    }

    /// Require the explicit disposable marker before a one-shot diagnostic may mutate state.
    pub(super) async fn verify_fixture(&self) -> io::Result<()> {
        self.require_fixture()?;
        self.require_database_marker(
            "ferry-runtime-disposable-v1",
            "expected the disposable fixture database marker",
        )
        .await
    }

    /// Admit the development writer only on an explicitly marked loopback database.
    pub(super) async fn verify_development_database(&self) -> io::Result<()> {
        if self.config.provenance != DatabaseProvenance::Local {
            return Err(io::Error::other(
                "development writers require local PostgreSQL",
            ));
        }
        self.require_database_marker(
            "ferry-runtime-development-v1",
            "expected the development runtime database marker",
        )
        .await
    }

    /// Read the database marker without modifying or borrowing an application session.
    async fn require_database_marker(
        &self,
        expected: &str,
        mismatch: &'static str,
    ) -> io::Result<()> {
        let pool = self.pool(1);
        let result = timeout(Duration::from_secs(2), async {
            let lease = pool.checkout().await?;
            let row = lease.client().query_one(
                "SELECT shobj_description(oid, 'pg_database') FROM pg_database WHERE datname = current_database()",
                &[],
            ).await.ok()?;
            let marker = row.try_get::<_, Option<String>>(0).ok()?;
            pool.release(lease);
            marker
        }).await;
        pool.close().await;
        // fail closed if the intended database cannot be attested
        if result.ok().flatten().as_deref() != Some(expected) {
            return Err(io::Error::other(mismatch));
        }
        Ok(())
    }

    /// Vet the physical endpoint before enabling TLS or reading a supplied trust bundle.
    pub(super) fn local(
        dsn: &str,
        verified_ca: Option<&Path>,
        node_compatible: bool,
    ) -> io::Result<Self> {
        let invalid = || {
            io::Error::other(
                "FERRY_LOCAL_DATABASE_URL must specify one numeric loopback host, a user, and a database",
            )
        };
        let config: Config = dsn.parse().map_err(|_| invalid())?;
        let host_ok = matches!(config.get_hosts(), [Host::Tcp(host)]
            if host.parse::<IpAddr>().is_ok_and(|address| address.is_loopback()));
        // hostaddr can redirect a nominal loopback hostname, so refuse overrides
        if !host_ok
            || !config.get_hostaddrs().is_empty()
            || config.get_ports().len() > 1
            || config.get_ports().contains(&0)
            || config.get_user().is_none_or(str::is_empty)
            || config.get_dbname().is_none_or(str::is_empty)
        {
            return Err(invalid());
        }
        let tls =
            super::postgres_tls::configure(config.get_ssl_mode(), verified_ca, node_compatible)?;
        Ok(Self {
            config: Arc::new(LocalConnect {
                dsn: config,
                tls,
                provenance: DatabaseProvenance::Local,
            }),
            idle: Mutex::new(None),
        })
    }

    /// Vet the canonical ECS DSN and require RDS-rooted DNS-authenticated TLS.
    pub(super) fn production(dsn: &str, rds_ca: &Path) -> io::Result<Self> {
        let config = production_config(dsn)?;
        let tls = super::postgres_tls::configure_production(rds_ca)?;
        Ok(Self {
            config: Arc::new(LocalConnect {
                dsn: config,
                tls: Some(tls),
                provenance: DatabaseProvenance::Production,
            }),
            idle: Mutex::new(None),
        })
    }

    /// Build one independent bounded application pool from the vetted connection.
    pub(super) fn pool(&self, size: usize) -> Pool {
        Pool {
            config: Arc::clone(&self.config),
            permits: Arc::new(Semaphore::new(size)),
            idle: std::sync::Mutex::new(Vec::with_capacity(size)),
        }
    }

    /// Reuse one exclusive session only after its complete successful query result.
    pub(super) async fn probe(&self) -> bool {
        let mut idle = self.idle.lock().await;
        let session = match idle.take().filter(|session| !session.is_closed()) {
            Some(session) => session,
            None => {
                // connection establishment is inside the same outer probe deadline
                let Some(session) = Session::connect(&self.config).await else {
                    return false;
                };
                session
            }
        };
        // cancellation before this return drops the checked-out session
        if session.probe().await {
            *idle = Some(session);
            true
        } else {
            false
        }
    }

    /// Close the retained socket after no new probe can start.
    pub(super) async fn close(&self) {
        let session = self.idle.lock().await.take();
        // do not hold the slot lock while waiting for termination
        if let Some(session) = session {
            session.close().await;
        }
    }
}

/// Parse only Terraform's production URL shape while discarding its Node-only flag.
fn production_config(dsn: &str) -> io::Result<Config> {
    let invalid = || io::Error::other("invalid production DATABASE_URL");
    let (address, query) = dsn.split_once('?').ok_or_else(invalid)?;
    // keep the deployed secret contract narrow and reject transport overrides
    if query != "sslmode=require&uselibpqcompat=true" {
        return Err(invalid());
    }
    let normalized = format!("{address}?sslmode=require");
    let config: Config = normalized.parse().map_err(|_| invalid())?;
    let host_ok = matches!(config.get_hosts(), [Host::Tcp(host)]
        if host.parse::<IpAddr>().is_err()
            && rustls::pki_types::ServerName::try_from(host.as_str()).is_ok());
    // hostaddr bypasses DNS resolution and cannot replace the certificate identity
    if !host_ok
        || !config.get_hostaddrs().is_empty()
        || config.get_ports().len() > 1
        || config.get_ports().contains(&0)
        || config.get_user().is_none_or(str::is_empty)
        || config.get_password().is_none_or(<[u8]>::is_empty)
        || config.get_dbname().is_none_or(str::is_empty)
    {
        return Err(invalid());
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a disconnected database value for provenance policy checks.
    fn disconnected(config: Config, provenance: DatabaseProvenance) -> ReadinessDatabase {
        ReadinessDatabase {
            config: Arc::new(LocalConnect {
                dsn: config,
                tls: None,
                provenance,
            }),
            idle: Mutex::new(None),
        }
    }

    /// Accept the exact generated ECS URL while retaining its DNS identity.
    #[test]
    fn production_accepts_canonical_terraform_url() {
        let config = production_config(
            "postgres://ferry:encoded%3Fsecret@database.us-west-2.rds.amazonaws.com:5432/ferry?sslmode=require&uselibpqcompat=true",
        )
        .expect("canonical production URL");
        assert_eq!(config.get_user(), Some("ferry"));
        assert_eq!(config.get_dbname(), Some("ferry"));
        assert_eq!(
            config.get_ssl_mode(),
            tokio_postgres::config::SslMode::Require
        );
        assert!(matches!(config.get_hosts(), [Host::Tcp(host)]
            if host == "database.us-west-2.rds.amazonaws.com"));
    }

    /// Refuse IP identities and every transport override outside Terraform's contract.
    #[test]
    fn production_rejects_unsafe_connection_options() {
        let unsafe_urls = [
            "postgres://ferry:secret@127.0.0.1:5432/ferry?sslmode=require&uselibpqcompat=true",
            "postgres://ferry:secret@database.invalid:5432/ferry?sslmode=disable&uselibpqcompat=true",
            "postgres://ferry:secret@database.invalid:5432/ferry?sslmode=require",
            "postgres://ferry:secret@database.invalid:5432/ferry?sslmode=require&uselibpqcompat=true&hostaddr=127.0.0.1",
            "postgres://ferry:secret@database.invalid:5432/ferry?sslmode=require&uselibpqcompat=true&sslnegotiation=direct",
            "postgres://ferry:secret@database.invalid:5432/ferry?uselibpqcompat=true&sslmode=require",
            "postgres://ferry@database.invalid:5432/ferry?sslmode=require&uselibpqcompat=true",
        ];
        // each variant either weakens TLS identity or diverges from the generated secret
        for dsn in unsafe_urls {
            assert!(production_config(dsn).is_err(), "accepted unsafe URL shape");
        }
    }

    /// Keep fixture writes unavailable to a production connection with the fixture name.
    #[test]
    fn production_provenance_is_never_fixture_eligible() {
        let config = production_config(
            "postgres://ferry:secret@database.invalid:5432/fixture?sslmode=require&uselibpqcompat=true",
        )
        .expect("production fixture-name URL");
        let database = disconnected(config, DatabaseProvenance::Production);
        assert!(database.require_fixture().is_err());
    }

    /// Preserve the existing loopback fixture admission before marker verification.
    #[test]
    fn local_provenance_remains_fixture_eligible() {
        let config = "postgres://fixture@127.0.0.1:5432/fixture?sslmode=disable"
            .parse()
            .expect("local fixture URL");
        let database = disconnected(config, DatabaseProvenance::Local);
        assert!(database.require_fixture().is_ok());
    }
}

pub(super) struct Pool {
    config: Arc<LocalConnect>,
    permits: Arc<Semaphore>,
    idle: std::sync::Mutex<Vec<Session>>,
}

pub(super) struct Lease {
    session: Session,
    config: Arc<LocalConnect>,
    reusable: AtomicBool,
    _permit: OwnedSemaphorePermit,
}

/// Distinguish a server-confirmed cancellation from an unresolved outcome.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum QueryFailure {
    Sql,
    Retired,
    DeadlineCancelled,
    DeadlineUnknown,
}

impl Lease {
    /// Retain the capacity permit for the entire use of this client.
    pub(super) fn client(&self) -> &Client {
        self.session.client()
    }

    /// Attempt cancellation only on this checked-out session and retain the query receipt.
    pub(super) async fn bounded<T>(
        &self,
        deadline: Instant,
        operation: impl Future<Output = Result<T, tokio_postgres::Error>>,
    ) -> Result<T, QueryFailure> {
        // don't start the operation if its caller has already exhausted the budget
        if Instant::now() >= deadline {
            return Err(QueryFailure::DeadlineUnknown);
        }
        // only a verified complete result may permit reuse after this attempt
        if !self.reusable.swap(false, Ordering::AcqRel) {
            return Err(QueryFailure::Retired);
        }
        let mut operation = std::pin::pin!(operation);
        match timeout_at(deadline, operation.as_mut()).await {
            Ok(Ok(value)) => {
                self.reusable.store(true, Ordering::Release);
                return Ok(value);
            }
            Ok(Err(_)) => return Err(QueryFailure::Sql),
            Err(_) => {}
        }
        let token = self.client().cancel_token();
        let cancel_deadline = Instant::now() + Duration::from_millis(400);
        // use the original verified transport and never retry a late query
        let cancellation = async {
            match &self.config.tls {
                Some(tls) => token.cancel_query(tls.clone()).await,
                None => token.cancel_query(NoTls).await,
            }
        };
        let _ = timeout_at(cancel_deadline, cancellation).await;
        // the wire CancelRequest is not an acknowledgement; check the original SQLSTATE
        match timeout_at(cancel_deadline, operation).await {
            Ok(Err(error))
                if error.code() == Some(&tokio_postgres::error::SqlState::QUERY_CANCELED) =>
            {
                Err(QueryFailure::DeadlineCancelled)
            }
            _ => Err(QueryFailure::DeadlineUnknown),
        }
    }
}

impl Pool {
    /// Acquire one exclusive socket without retaining a mutex during connect or queries.
    pub(super) async fn checkout(&self) -> Option<Lease> {
        let permit = Arc::clone(&self.permits).acquire_owned().await.ok()?;
        let idle = self.idle.lock().expect("PostgreSQL pool").pop();
        let session = match idle.filter(|session| !session.is_closed()) {
            Some(session) => session,
            None => Session::connect(&self.config).await?,
        };
        Some(Lease {
            session,
            config: Arc::clone(&self.config),
            reusable: AtomicBool::new(true),
            _permit: permit,
        })
    }

    /// Return a session only after the operation's complete successful boundary.
    pub(super) fn release(&self, lease: Lease) {
        let Lease {
            session,
            reusable,
            _permit,
            ..
        } = lease;
        // dropping a lease instead of releasing it retires the physical socket
        let mut idle = self.idle.lock().expect("PostgreSQL pool");
        // a late release cannot resurrect a closed pool
        if reusable.into_inner() && !self.permits.is_closed() {
            idle.push(session);
        }
    }

    /// Close the idle sessions after all admitted effects have settled.
    pub(super) async fn close(&self) {
        self.permits.close();
        let idle = std::mem::take(&mut *self.idle.lock().expect("PostgreSQL pool"));
        // each connection has its own bounded graceful close
        for session in idle {
            session.close().await;
        }
    }
}

/// Confirm the database cancels the exact fixture query and retire its session.
pub(super) async fn verify_cancellation(database: &ReadinessDatabase) -> io::Result<()> {
    let pool = database.pool(1);
    let result = timeout(Duration::from_secs(5), observe_cancellation(&pool)).await;
    pool.close().await;
    match result {
        Ok(Some(())) => Ok(()),
        _ => Err(io::Error::other(
            "disposable PostgreSQL cancellation unconfirmed",
        )),
    }
}

/// Exercise the real cancel and recovery path without mutating a database row.
async fn observe_cancellation(pool: &Pool) -> Option<()> {
    let lease = pool.checkout().await?;
    let identity = lease
        .client()
        .query_one("SELECT pg_backend_pid()", &[])
        .await
        .ok()?
        .try_get::<_, i32>(0)
        .ok()?;
    let limit = Instant::now() + Duration::from_millis(500);
    let cancelled = lease
        .bounded(limit, lease.client().query_one("SELECT pg_sleep(20)", &[]))
        .await;
    // require the original query's SQLSTATE rather than a successful cancel socket
    if !matches!(cancelled, Err(QueryFailure::DeadlineCancelled)) {
        return None;
    }
    // even a late release cannot make a canceled session reusable
    pool.release(lease);
    let next = pool.checkout().await?;
    let replacement = next
        .client()
        .query_one("SELECT pg_backend_pid()", &[])
        .await
        .ok()?
        .try_get::<_, i32>(0)
        .ok()?;
    pool.release(next);
    (identity != replacement).then_some(())
}
