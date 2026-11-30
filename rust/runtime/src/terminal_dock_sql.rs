//! Bind terminal dock scans to one bounded read-only PostgreSQL pool.

use super::postgres::{Pool, ReadinessDatabase};
use ferry_application::persistence::wsf_terminal_docks_sql::{
    WSF_TERMINAL_DOCKS_SCAN_SQL, WsfTerminalDockSqlRow, WsfTerminalDockSqlTransport,
    WsfTerminalDockTimestamp,
};
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::{Semaphore, oneshot},
    task::JoinSet,
    time::timeout,
};
use tokio_postgres::Row;

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);
type ReadResult = Result<Vec<WsfTerminalDockSqlRow>, DatabaseError>;
type ReadFuture<'a> = Pin<Box<dyn Future<Output = ReadResult> + Send + 'a>>;

pub(super) struct Database {
    reads: Pool,
    admission: Arc<Semaphore>,
    tasks: Mutex<JoinSet<()>>,
}

impl Database {
    /// Reserve one physical reader because the cache owner serializes dock refreshes.
    pub(super) fn new(database: &ReadinessDatabase) -> Arc<Self> {
        Arc::new(Self {
            reads: database.pool(1),
            admission: Arc::new(Semaphore::new(8)),
            tasks: Mutex::new(JoinSet::new()),
        })
    }

    /// Give the terminal cache only the installed dock-read transport.
    pub(super) fn effects(self: &Arc<Self>) -> Effects {
        Effects(Arc::clone(self))
    }

    /// Drain every admitted read before closing its private physical pool.
    pub(super) async fn close(&self) {
        self.admission.close();
        let mut tasks = std::mem::take(&mut *self.tasks.lock().expect("terminal dock tasks"));
        // bound shutdown even if a database peer stops answering during a scan
        if timeout(OPERATION_LIMIT, async {
            while tasks.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            tasks.shutdown().await;
        }
        self.reads.close().await;
    }

    /// Transfer one exact scan to task custody before returning its observer.
    fn issue<'a>(self: &Arc<Self>, sql: &'static str) -> ReadFuture<'a> {
        // refuse alternate statements before opening any database capability
        if sql != WSF_TERMINAL_DOCKS_SCAN_SQL {
            return Box::pin(std::future::ready(Err(DatabaseError::Projection)));
        }
        let (sender, receiver) = oneshot::channel();
        let mut tasks = self.tasks.lock().expect("terminal dock tasks");
        // remove completed scans before applying the retained task bound
        while tasks.try_join_next().is_some() {}
        let Ok(permit) = Arc::clone(&self.admission).try_acquire_owned() else {
            let _ = sender.send(Err(DatabaseError::Unavailable));
            return Box::pin(
                async move { receiver.await.unwrap_or(Err(DatabaseError::Unavailable)) },
            );
        };
        let database = Arc::clone(self);
        tasks.spawn(async move {
            let _permit = permit;
            let result = timeout(OPERATION_LIMIT, scan(database, sql))
                .await
                .unwrap_or(Err(DatabaseError::Unavailable));
            let _ = sender.send(result);
        });
        Box::pin(async move { receiver.await.unwrap_or(Err(DatabaseError::Unavailable)) })
    }
}

pub(super) struct Effects(Arc<Database>);

#[derive(Debug, Eq, PartialEq)]
pub(super) enum DatabaseError {
    Projection,
    Unavailable,
}

impl WsfTerminalDockSqlTransport for Effects {
    type Error = DatabaseError;
    type LoadFuture<'a>
        = ReadFuture<'a>
    where
        Self: 'a;

    /// Execute only the installed unfiltered, unordered terminal settings scan.
    fn load_terminal_docks<'a>(&'a mut self, sql: &'static str) -> Self::LoadFuture<'a> {
        self.0.issue(sql)
    }
}

/// Read every selected row in physical driver order and recycle only a healthy session.
async fn scan(database: Arc<Database>, sql: &'static str) -> ReadResult {
    let lease = database
        .reads
        .checkout()
        .await
        .ok_or(DatabaseError::Unavailable)?;
    let queried = lease.client().query(sql, &[]).await;
    // a failed or canceled query retires its connection instead of pooling it
    let rows = match queried {
        Ok(rows) => {
            database.reads.release(lease);
            rows
        }
        Err(_) => return Err(DatabaseError::Unavailable),
    };
    rows.into_iter().map(project).collect()
}

/// Decode the exact installed Sequelize projection without accepting column drift.
fn project(row: Row) -> Result<WsfTerminalDockSqlRow, DatabaseError> {
    Ok(WsfTerminalDockSqlRow {
        terminal_id: row.try_get(0).map_err(|_| DatabaseError::Projection)?,
        booth_latitude: row.try_get(1).map_err(|_| DatabaseError::Projection)?,
        booth_longitude: row.try_get(2).map_err(|_| DatabaseError::Projection)?,
        dock_latitude: row.try_get(3).map_err(|_| DatabaseError::Projection)?,
        dock_longitude: row.try_get(4).map_err(|_| DatabaseError::Projection)?,
        created_at: timestamp(row.try_get(5).map_err(|_| DatabaseError::Projection)?)?,
        updated_at: timestamp(row.try_get(6).map_err(|_| DatabaseError::Projection)?)?,
    })
}

/// Convert PostgreSQL's decoded timestamp to the persistence contract's signed microseconds.
fn timestamp(value: SystemTime) -> Result<WsfTerminalDockTimestamp, DatabaseError> {
    // preserve timestamps on either side of the Unix epoch without unsigned wraparound
    let micros = match value.duration_since(UNIX_EPOCH) {
        Ok(duration) => {
            i128::try_from(duration.as_micros()).map_err(|_| DatabaseError::Projection)?
        }
        Err(error) => {
            -i128::try_from(error.duration().as_micros()).map_err(|_| DatabaseError::Projection)?
        }
    };
    Ok(WsfTerminalDockTimestamp {
        unix_micros: i64::try_from(micros).map_err(|_| DatabaseError::Projection)?,
    })
}
