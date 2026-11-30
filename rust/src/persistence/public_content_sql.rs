//! Held SQL ownership for the public content singleton and published notices.

use std::future::Future;

use super::keyed_find_or_create::{
    KeyedFindOrCreateError, KeyedFindOrCreatePort, KeyedReadScope, keyed_find_or_create,
};
use crate::api::public_content_read::{
    PUBLIC_ANNOUNCEMENT_READ, PUBLIC_SITE_CONTROL_READ_OR_CREATE, PublicAnnouncement,
    PublicAnnouncementRead, PublicContentReadEffects, PublicSiteControlReadOrCreate,
    PublicSiteControlRow, StartedPublicContentRead,
};

/// Preserve the installed SiteControl model lookup with a bound singleton key.
pub const PUBLIC_SITE_CONTROL_SELECT_SQL: &str = r#"SELECT "adsEnabled", "crawlerPolicy", "key", "leaderboardIndexingEnabled", "leaderboardSharingEnabled", "maintenanceEnabled", "maintenanceMessage", "createdAt", "updatedAt" FROM "SiteControls" AS "SiteControl" WHERE "SiteControl"."key" = $1;"#;

/// Insert the exact model defaults, using the key conflict as the source race branch.
/// The prepared bind order is key, crawler JSON, indexing, sharing, maintenance,
/// message, ads enabled, and one Sequelize-managed creation/update timestamp.
pub const PUBLIC_SITE_CONTROL_CREATE_SQL: &str = r#"INSERT INTO "SiteControls" ("key", "crawlerPolicy", "leaderboardIndexingEnabled", "leaderboardSharingEnabled", "maintenanceEnabled", "maintenanceMessage", "adsEnabled", "createdAt", "updatedAt") VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8) ON CONFLICT ("key") DO NOTHING RETURNING "adsEnabled", "crawlerPolicy", "key", "leaderboardIndexingEnabled", "leaderboardSharingEnabled", "maintenanceEnabled", "maintenanceMessage", "createdAt", "updatedAt";"#;

/// Read only the actual published field projection in the database's source order.
pub const PUBLIC_ANNOUNCEMENT_SELECT_SQL: &str = r#"SELECT "id", "title", "body" FROM "Announcements" AS "Announcement" WHERE "Announcement"."published" = true ORDER BY "Announcement"."updatedAt" DESC, "Announcement"."id" ASC;"#;

/// Distinguish the initial transaction-owned read from the source conflict reread.
pub type PublicSiteControlReadScope<'a, T> = KeyedReadScope<'a, T>;

/// Retain exact defaults and the model-managed timestamp for a singleton creation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicSiteControlCreateBind {
    pub request: PublicSiteControlReadOrCreate,
    pub ads_enabled: bool,
    pub created_updated_at_millis: i64,
}

/// Keep each database failure distinct without inventing a content default.
#[derive(Debug, Eq, PartialEq)]
pub enum PublicContentSqlError<E> {
    NoncanonicalRequest,
    Begin(E),
    Read(E),
    Create(E),
    ConflictMissing,
    Commit(E),
    Announcements(E),
    ExecutionUnavailable,
}

/// The future driver owns the actual DB connection and transaction; no driver is selected here.
pub trait PublicContentSqlTransport: Send {
    type Error: Send + 'static;
    type Transaction: Send + 'static;

    /// Start the internal singleton transaction before inspecting the current row.
    fn begin_site_control(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// Return at most one primary-key row from the specified transaction scope.
    fn select_site_control<'a>(
        &'a mut self,
        scope: PublicSiteControlReadScope<'a, Self::Transaction>,
        sql: &'static str,
        request: PublicSiteControlReadOrCreate,
    ) -> impl Future<Output = Result<Option<PublicSiteControlRow>, Self::Error>> + Send + 'a;

    /// Sample the source creation clock only after the initial lookup is absent.
    fn sample_site_control_create_millis(&mut self) -> i64;

    /// Return the created row or None only for the exact key conflict; other errors stay errors.
    fn insert_site_control<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: PublicSiteControlCreateBind,
    ) -> impl Future<Output = Result<Option<PublicSiteControlRow>, Self::Error>> + Send + 'a;

    /// Observe the internal commit even when the source find-or-create body rejected.
    fn commit_site_control(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Return the actual published projection without re-sorting or adding private fields.
    fn select_public_announcements(
        &mut self,
        sql: &'static str,
        request: PublicAnnouncementRead,
    ) -> impl Future<Output = Result<Vec<PublicAnnouncement>, Self::Error>> + Send;
}

/// Identify the two separately admitted public content operations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicContentSqlReadKind {
    SiteControl,
    Announcements,
}

/// Future executor boundary: issued tasks outlive discarded observation receipts.
pub trait PublicContentSqlTaskOwner {
    type Transport: PublicContentSqlTransport + 'static;
    type Read<T: Send + 'static>: StartedPublicContentRead<
            Output = T,
            Error = PublicContentSqlError<<Self::Transport as PublicContentSqlTransport>::Error>,
        >;

    /// Obtain an owned transport capability without executing or checking out a connection.
    fn transport(&mut self, kind: PublicContentSqlReadKind) -> Self::Transport;

    /// Transfer the operation before returning its non-canceling observation receipt.
    fn issue<T: Send + 'static>(
        &mut self,
        operation: impl Future<
            Output = Result<
                T,
                PublicContentSqlError<<Self::Transport as PublicContentSqlTransport>::Error>,
            >,
        > + Send
        + 'static,
    ) -> Self::Read<T>;
}

/// Connect the public service's two start ports to the actual held SQL owner.
pub struct PublicContentSqlEffects<O> {
    owner: O,
}

impl<O> PublicContentSqlEffects<O> {
    /// Retain an executor-owned adapter without introducing any database dependency.
    pub fn new(owner: O) -> Self {
        Self { owner }
    }
}

impl<O: PublicContentSqlTaskOwner> PublicContentReadEffects for PublicContentSqlEffects<O> {
    type Error = PublicContentSqlError<<O::Transport as PublicContentSqlTransport>::Error>;
    type SiteControlRead = O::Read<PublicSiteControlRow>;
    type AnnouncementRead = O::Read<Vec<PublicAnnouncement>>;

    /// Start the exact transaction owner on an independently retained transport.
    fn start_site_control_read_or_create(
        &mut self,
        request: PublicSiteControlReadOrCreate,
    ) -> Self::SiteControlRead {
        // reject a detached request before acquiring any transport capability
        if request != PUBLIC_SITE_CONTROL_READ_OR_CREATE {
            return self.owner.issue(std::future::ready(Err(
                PublicContentSqlError::NoncanonicalRequest,
            )));
        }
        let mut transport = self.owner.transport(PublicContentSqlReadKind::SiteControl);
        self.owner
            .issue(async move { load_public_site_control(&mut transport, request).await })
    }

    /// Start the exact published announcement read on its separate transport.
    fn start_published_announcements(
        &mut self,
        request: PublicAnnouncementRead,
    ) -> Self::AnnouncementRead {
        // preserve the published-only public projection even for a direct port caller
        if request != PUBLIC_ANNOUNCEMENT_READ {
            return self.owner.issue(std::future::ready(Err(
                PublicContentSqlError::NoncanonicalRequest,
            )));
        }
        let mut transport = self
            .owner
            .transport(PublicContentSqlReadKind::Announcements);
        self.owner
            .issue(async move { load_public_announcements(&mut transport, request).await })
    }
}

/// Own the original internal find-or-create sequencing, including its finally commit.
pub async fn load_public_site_control<T: PublicContentSqlTransport>(
    transport: &mut T,
    request: PublicSiteControlReadOrCreate,
) -> Result<PublicSiteControlRow, PublicContentSqlError<T::Error>> {
    // prohibit any other key or defaults before beginning the singleton transaction
    if request != PUBLIC_SITE_CONTROL_READ_OR_CREATE {
        return Err(PublicContentSqlError::NoncanonicalRequest);
    }
    keyed_find_or_create(&mut SiteControlPort(transport), request)
        .await
        .map_err(|error| match error {
            KeyedFindOrCreateError::Begin(error) => PublicContentSqlError::Begin(error),
            KeyedFindOrCreateError::Read(error) => PublicContentSqlError::Read(error),
            KeyedFindOrCreateError::Create(error) => PublicContentSqlError::Create(error),
            KeyedFindOrCreateError::ConflictMissing => PublicContentSqlError::ConflictMissing,
            KeyedFindOrCreateError::Commit(error) => PublicContentSqlError::Commit(error),
        })
}

struct SiteControlPort<'a, T>(&'a mut T);

impl<T: PublicContentSqlTransport> KeyedFindOrCreatePort for SiteControlPort<'_, T> {
    type Request = PublicSiteControlReadOrCreate;
    type Row = PublicSiteControlRow;
    type Error = T::Error;
    type Transaction = T::Transaction;

    /// Begin the exact site-control transaction through its driver owner.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.0.begin_site_control()
    }

    /// Bind the fixed singleton query in the generic transaction scope.
    fn select<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        request: Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        self.0
            .select_site_control(scope, PUBLIC_SITE_CONTROL_SELECT_SQL, request)
    }

    /// Sample the creation clock only when the keyed owner admits the insert.
    fn create<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        request: Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        let bind = PublicSiteControlCreateBind {
            request,
            ads_enabled: false,
            created_updated_at_millis: self.0.sample_site_control_create_millis(),
        };
        self.0
            .insert_site_control(transaction, PUBLIC_SITE_CONTROL_CREATE_SQL, bind)
    }

    /// Commit the same site-control transaction, preserving the shared finally rule.
    fn commit(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.0.commit_site_control(transaction)
    }
}

/// Execute the independent published notice query with its exact database order.
pub async fn load_public_announcements<T: PublicContentSqlTransport>(
    transport: &mut T,
    request: PublicAnnouncementRead,
) -> Result<Vec<PublicAnnouncement>, PublicContentSqlError<T::Error>> {
    // prohibit nonpublic or reordered projections before the database read
    if request != PUBLIC_ANNOUNCEMENT_READ {
        return Err(PublicContentSqlError::NoncanonicalRequest);
    }
    transport
        .select_public_announcements(PUBLIC_ANNOUNCEMENT_SELECT_SQL, request)
        .await
        .map_err(PublicContentSqlError::Announcements)
}

#[cfg(test)]
#[path = "public_content_sql_tests.rs"]
pub(crate) mod tests;
