//! Compose normalized bulletin cache identity, detached notification custody, and SQL lifecycle work.

use std::fmt;

use crate::persistence::wsf_bulletin_sql::{
    WsfBulletinIntegerError, WsfBulletinModelInput, WsfBulletinPersistOutcome, WsfBulletinSqlError,
    WsfBulletinSqlTransport, find_active_wsf_bulletin, persist_active_wsf_bulletin_after_find,
    prepare_wsf_bulletin_model,
};

use super::{
    wsf_bulletin_cache::{
        WsfBulletinCache, WsfBulletinCacheError, WsfBulletinCreationPreparation, WsfBulletinHandle,
        WsfBulletinInput, WsfBulletinNormalizationAuthority, sort_wsf_bulletins,
    },
    wsf_bulletin_notifications::{
        WsfBulletinDateError, WsfBulletinNotification, WsfBulletinNotificationSkip,
    },
    wsf_terminal_refresh::TerminalBulletinRecord,
};

/// Return rejected detached work to the caller instead of losing its original payload.
#[derive(Debug, PartialEq)]
pub struct WsfBulletinNotificationTaskStartError<E> {
    pub notification: Box<WsfBulletinNotification>,
    pub source: E,
}

/// Transfer one owned notification future to an explicit detached-task supervisor.
pub trait WsfBulletinNotificationTaskAuthority {
    type Custody;
    type Error;

    /// Start and retain one complete notification actor task without claiming provider acceptance.
    fn start_owned_bulletin_notification_task(
        &mut self,
        notification: WsfBulletinNotification,
    ) -> Result<Self::Custody, WsfBulletinNotificationTaskStartError<Self::Error>>;
}

/// Report the constructor-only branch without conflating task custody with delivery.
pub enum WsfBulletinTerminalNotification<C> {
    Existing,
    Skipped(WsfBulletinNotificationSkip),
    DetachedTaskCustody(C),
}

/// Return the stable model handle together with its exact creation branch.
pub struct WsfBulletinTerminalCacheUpdate<C> {
    pub bulletin: WsfBulletinHandle,
    pub notification: WsfBulletinTerminalNotification<C>,
    pub was_created: bool,
}

/// Keep the composed cache method's three generic evidence types readable.
pub type WsfBulletinTerminalCacheResult<H, T, C> =
    Result<WsfBulletinTerminalCacheUpdate<C>, WsfBulletinTerminalCacheError<H, T>>;

/// Preserve cache, guard, and task-start rejection at their owning boundaries.
pub enum WsfBulletinTerminalCacheError<H, T> {
    Normalize(WsfBulletinCacheError<H>),
    CreationDate {
        bulletin: WsfBulletinHandle,
        source: WsfBulletinDateError,
    },
    NotificationTask {
        bulletin: WsfBulletinHandle,
        source: WsfBulletinNotificationTaskStartError<T>,
    },
}

impl<H, T> fmt::Debug for WsfBulletinTerminalCacheError<H, T>
where
    H: fmt::Debug,
    T: fmt::Debug,
{
    /// Expose typed causes without leaking normalized bulletin content.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Normalize(source) => formatter.debug_tuple("Normalize").field(source).finish(),
            Self::CreationDate { source, .. } => formatter
                .debug_struct("CreationDate")
                .field("source", source)
                .finish_non_exhaustive(),
            Self::NotificationTask { source, .. } => formatter
                .debug_struct("NotificationTask")
                .field("source", &source.source)
                .finish_non_exhaustive(),
        }
    }
}

/// Keep integer-domain rejection separate from SQL transport evidence.
#[derive(Debug, PartialEq)]
pub enum WsfBulletinTerminalPersistError<E> {
    Integer(WsfBulletinIntegerError),
    Sql(WsfBulletinSqlError<E>),
}

/// Own the sole mutable Bulletin cache beside its reviewed normalization and task authorities.
pub struct WsfBulletinTerminalAdapter<A, N> {
    cache: WsfBulletinCache,
    normalization: A,
    notification_tasks: N,
    startup_time_seconds: f64,
}

impl<A, N> WsfBulletinTerminalAdapter<A, N>
where
    A: WsfBulletinNormalizationAuthority,
    N: WsfBulletinNotificationTaskAuthority,
{
    /// Bind one captured process startup clock to the cache and task owners.
    pub fn new(startup_time_seconds: f64, normalization: A, notification_tasks: N) -> Self {
        Self {
            cache: WsfBulletinCache::default(),
            normalization,
            notification_tasks,
            startup_time_seconds,
        }
    }

    /// Map one terminal record, update stable cache identity, and transfer creation work immediately.
    pub fn get_or_update(
        &mut self,
        record: &TerminalBulletinRecord,
    ) -> WsfBulletinTerminalCacheResult<A::HtmlError, N::Error, N::Custody> {
        let input = WsfBulletinInput {
            body_html: record.body_html.clone(),
            body_text: None,
            date: record.date,
            terminal_id: record.terminal_id.clone(),
            title: record.title.clone(),
            url: Some(record.url.clone()),
        };
        let update = self
            .cache
            .get_or_update(&input, &mut self.normalization)
            .map_err(WsfBulletinTerminalCacheError::Normalize)?;
        let bulletin = update.bulletin;
        // existing getOrUpdate calls never repeat constructor notification work
        let Some(creation) = update.creation_notification else {
            return Ok(WsfBulletinTerminalCacheUpdate {
                bulletin,
                notification: WsfBulletinTerminalNotification::Existing,
                was_created: false,
            });
        };
        let preparation = creation
            .prepare(self.startup_time_seconds, &mut self.normalization)
            .map_err(|source| WsfBulletinTerminalCacheError::CreationDate {
                bulletin: bulletin.clone(),
                source,
            })?;
        let notification = match preparation {
            WsfBulletinCreationPreparation::Skipped(skip) => {
                WsfBulletinTerminalNotification::Skipped(skip)
            }
            WsfBulletinCreationPreparation::Ready(notification) => {
                let custody = self
                    .notification_tasks
                    .start_owned_bulletin_notification_task(notification)
                    .map_err(|source| WsfBulletinTerminalCacheError::NotificationTask {
                        bulletin: bulletin.clone(),
                        source,
                    })?;
                WsfBulletinTerminalNotification::DetachedTaskCustody(custody)
            }
        };
        Ok(WsfBulletinTerminalCacheUpdate {
            bulletin,
            notification,
            was_created: true,
        })
    }

    /// Read the normalized ID used by terminal active-membership projection.
    pub fn bulletin_id(&self, bulletin: &WsfBulletinHandle) -> String {
        bulletin.publication().id.clone()
    }

    /// Sort only the current terminal's active handles while retaining cache object identity.
    pub fn sort(&self, mut bulletins: Vec<WsfBulletinHandle>) -> Vec<WsfBulletinHandle> {
        sort_wsf_bulletins(&mut bulletins);
        bulletins
    }

    /// Retain one cached handle for integration checks without exposing mutation authority.
    pub fn get(&self, id: &str) -> Option<WsfBulletinHandle> {
        self.cache.get(id)
    }

    /// Return both injected authorities after the held adapter is retired.
    pub fn into_authorities(self) -> (A, N) {
        (self.normalization, self.notification_tasks)
    }
}

/// Find by the stable ID, then project the current retained publication like the source model.
pub async fn persist_wsf_terminal_bulletin<T>(
    bulletin: &WsfBulletinHandle,
    seen_at_seconds: f64,
    transport: &mut T,
) -> Result<WsfBulletinPersistOutcome, WsfBulletinTerminalPersistError<T::Error>>
where
    T: WsfBulletinSqlTransport,
{
    let bulletin_id = bulletin.publication().id.clone();
    let existing = find_active_wsf_bulletin(transport, &bulletin_id)
        .await
        .map_err(WsfBulletinTerminalPersistError::Sql)?;
    // the source reads every mutable model field only after findByPk settles
    let publication = bulletin.publication();
    let accepted = prepare_wsf_bulletin_model(WsfBulletinModelInput {
        body_html: &publication.body_html,
        body_text: &publication.body_text,
        date: publication.date,
        id: &publication.id,
        ignore_all: publication.ignore_all,
        level: publication.level,
        raw_title: &publication.raw_title,
        seen_at: seen_at_seconds,
        terminal_id: &publication.terminal_id,
        title: &publication.title,
        url: publication.url.as_deref(),
    })
    .map_err(WsfBulletinTerminalPersistError::Integer)?;
    persist_active_wsf_bulletin_after_find(transport, existing, &accepted)
        .await
        .map_err(WsfBulletinTerminalPersistError::Sql)
}

#[cfg(test)]
#[path = "wsf_bulletin_terminal_adapter_tests.rs"]
pub(crate) mod tests;
