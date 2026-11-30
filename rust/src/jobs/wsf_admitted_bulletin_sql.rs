//! Fence each new terminal bulletin SQL effect while retaining already-admitted work.

use std::{future::Future, pin::Pin};

use super::wsf_job_json_async_provider::WsfJobJsonAdmissionError;
use crate::persistence::wsf_bulletin_sql::{
    WsfBulletinInsertError, WsfBulletinRow, WsfBulletinSqlTransport, WsfBulletinStatement,
    WsfBulletinTimestamp,
};

/// Distinguish the three physical source SQL effect boundaries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfBulletinSqlEffect {
    Find,
    Insert,
    Update,
}

/// Revalidate operation ownership before each actual database effect starts.
pub trait WsfBulletinSqlAdmission {
    /// Admit the exact immediate SQL effect or return its ownership failure.
    fn admit_bulletin_sql(
        &self,
        effect: WsfBulletinSqlEffect,
    ) -> Result<(), WsfJobJsonAdmissionError>;
}

/// Keep local admission rejection separate from a settled database failure.
#[derive(Debug, PartialEq)]
pub enum WsfAdmittedBulletinSqlError<E> {
    Admission {
        effect: WsfBulletinSqlEffect,
        source: WsfJobJsonAdmissionError,
    },
    Database(E),
}

/// Reuse the actual SQL transport, never a second database owner.
pub struct WsfAdmittedBulletinSqlTransport<'a, T, A> {
    transport: &'a mut T,
    authority: &'a A,
}

impl<'a, T, A> WsfAdmittedBulletinSqlTransport<'a, T, A> {
    /// Bind the same operation gate used by the current long refresh.
    pub const fn new(transport: &'a mut T, authority: &'a A) -> Self {
        Self {
            transport,
            authority,
        }
    }
}

type SqlFuture<'a, R> = Pin<Box<dyn Future<Output = R> + 'a>>;

impl<T, A> WsfBulletinSqlTransport for WsfAdmittedBulletinSqlTransport<'_, T, A>
where
    T: WsfBulletinSqlTransport,
    T::Error: 'static,
    A: WsfBulletinSqlAdmission,
{
    type Error = WsfAdmittedBulletinSqlError<T::Error>;
    type FindFuture<'a>
        = SqlFuture<'a, Result<Option<WsfBulletinRow>, Self::Error>>
    where
        Self: 'a;
    type InsertFuture<'a>
        = SqlFuture<'a, Result<(), WsfBulletinInsertError<Self::Error>>>
    where
        Self: 'a;
    type UpdateFuture<'a>
        = SqlFuture<'a, Result<(), Self::Error>>
    where
        Self: 'a;

    /// Retain the installed model timestamp authority without performing SQL.
    fn timestamp_now(&mut self) -> WsfBulletinTimestamp {
        self.transport.timestamp_now()
    }

    /// Admit the source find immediately and preserve its accepted completion.
    fn find_bulletin<'a>(
        &'a mut self,
        statement: &'a WsfBulletinStatement<'a>,
    ) -> Self::FindFuture<'a> {
        let pending = self
            .authority
            .admit_bulletin_sql(WsfBulletinSqlEffect::Find)
            .map(|()| self.transport.find_bulletin(statement))
            .map_err(|source| WsfAdmittedBulletinSqlError::Admission {
                effect: WsfBulletinSqlEffect::Find,
                source,
            });
        Box::pin(async move {
            pending?
                .await
                .map_err(WsfAdmittedBulletinSqlError::Database)
        })
    }

    /// Admit the insert after the find settles; only real uniqueness errors retain race authority.
    fn insert_bulletin<'a>(
        &'a mut self,
        statement: &'a WsfBulletinStatement<'a>,
    ) -> Self::InsertFuture<'a> {
        let pending = self
            .authority
            .admit_bulletin_sql(WsfBulletinSqlEffect::Insert)
            .map(|()| self.transport.insert_bulletin(statement))
            .map_err(|source| {
                WsfBulletinInsertError::Other(WsfAdmittedBulletinSqlError::Admission {
                    effect: WsfBulletinSqlEffect::Insert,
                    source,
                })
            });
        Box::pin(async move {
            pending?.await.map_err(|source| match source {
                WsfBulletinInsertError::UniqueConstraint(source) => {
                    WsfBulletinInsertError::UniqueConstraint(WsfAdmittedBulletinSqlError::Database(
                        source,
                    ))
                }
                WsfBulletinInsertError::Other(source) => {
                    WsfBulletinInsertError::Other(WsfAdmittedBulletinSqlError::Database(source))
                }
            })
        })
    }

    /// Admit each existing-instance, race, or inactive bulk update independently.
    fn update_bulletins<'a>(
        &'a mut self,
        statement: &'a WsfBulletinStatement<'a>,
    ) -> Self::UpdateFuture<'a> {
        let pending = self
            .authority
            .admit_bulletin_sql(WsfBulletinSqlEffect::Update)
            .map(|()| self.transport.update_bulletins(statement))
            .map_err(|source| WsfAdmittedBulletinSqlError::Admission {
                effect: WsfBulletinSqlEffect::Update,
                source,
            });
        Box::pin(async move {
            pending?
                .await
                .map_err(WsfAdmittedBulletinSqlError::Database)
        })
    }
}

#[cfg(test)]
#[path = "wsf_admitted_bulletin_sql_tests.rs"]
mod tests;
