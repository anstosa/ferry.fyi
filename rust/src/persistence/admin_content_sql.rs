//! Prepared SQL ownership and detached composition for the owner content service.

use std::future::Future;

use super::{
    keyed_find_or_create::{
        KeyedFindOrCreateError, KeyedFindOrCreatePort, KeyedReadScope, keyed_find_or_create,
    },
    public_content_sql::{
        PUBLIC_SITE_CONTROL_CREATE_SQL, PUBLIC_SITE_CONTROL_SELECT_SQL, PublicContentSqlEffects,
        PublicContentSqlError, PublicContentSqlTaskOwner, PublicContentSqlTransport,
        PublicSiteControlCreateBind,
    },
};
use crate::api::{
    admin_content_policy::{AdminAnnouncement, CrawlerPolicy},
    admin_content_service::{
        ADMIN_ANNOUNCEMENT_READ, AdminAnnouncementFindOrCreate, AdminAnnouncementRead,
        AdminAnnouncementUpdate, AdminContentServiceEffects, AdminSiteControlRow,
        AdminSiteControlUpdate,
    },
    public_content_read::{
        PUBLIC_SITE_CONTROL_READ_OR_CREATE, PublicContent, PublicSiteControlReadOrCreate,
        StartedPublicContentRead, StoredCrawlerPolicy, read_public_content,
    },
};

/// Select every model field needed to retain an announcement instance.
pub const ADMIN_ANNOUNCEMENT_SELECT_BY_ID_SQL: &str = r#"SELECT "body", "id", "published", "title", "createdAt", "updatedAt" FROM "Announcements" AS "Announcement" WHERE "Announcement"."id" = $1;"#;

/// Insert source defaults while admitting only the exact primary-key race branch.
pub const ADMIN_ANNOUNCEMENT_CREATE_SQL: &str = r#"INSERT INTO "Announcements" ("body", "id", "published", "title", "createdAt", "updatedAt") VALUES ($1, $2, $3, $4, $5, $5) ON CONFLICT ("id") DO NOTHING RETURNING "body", "id", "published", "title", "createdAt", "updatedAt";"#;

/// Preserve the unfiltered owner query and installed model field projection.
pub const ADMIN_ANNOUNCEMENT_SELECT_ALL_SQL: &str = r#"SELECT "body", "id", "published", "title", "createdAt", "updatedAt" FROM "Announcements" AS "Announcement" ORDER BY "Announcement"."updatedAt" DESC, "Announcement"."id" ASC;"#;

/// Full stored JSON needed to reproduce Sequelize deep dirty comparisons.
#[derive(Clone, Debug, PartialEq)]
pub enum AdminStoredJsonValue {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<AdminStoredJsonValue>),
    Object(Vec<(String, AdminStoredJsonValue)>),
}

/// Full singleton instance state retained between find-or-create and update.
#[derive(Clone, Debug, PartialEq)]
pub struct AdminSiteControlStoredRow {
    pub crawler_policy: AdminStoredJsonValue,
    pub leaderboard_indexing_enabled: bool,
    pub leaderboard_sharing_enabled: bool,
    pub maintenance_enabled: bool,
    pub maintenance_message: String,
}

/// Exact typed values passed to prepared statements.
#[derive(Clone, Debug, PartialEq)]
pub enum AdminContentSqlBind {
    Boolean(bool),
    CrawlerPolicy(CrawlerPolicy),
    Text(String),
    TimestampMillis(i64),
    Uuid(String),
}

/// Closed update fields prevent dynamic SQL identifiers from crossing the port.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminContentUpdateField {
    AnnouncementBody,
    AnnouncementPublished,
    AnnouncementTitle,
    CrawlerPolicy,
    LeaderboardIndexingEnabled,
    LeaderboardSharingEnabled,
    MaintenanceEnabled,
    MaintenanceMessage,
    UpdatedAt,
}

impl AdminContentUpdateField {
    /// Return the installed quoted database column.
    const fn quoted_column(self) -> &'static str {
        match self {
            Self::AnnouncementBody => r#""body""#,
            Self::AnnouncementPublished => r#""published""#,
            Self::AnnouncementTitle => r#""title""#,
            Self::CrawlerPolicy => r#""crawlerPolicy""#,
            Self::LeaderboardIndexingEnabled => r#""leaderboardIndexingEnabled""#,
            Self::LeaderboardSharingEnabled => r#""leaderboardSharingEnabled""#,
            Self::MaintenanceEnabled => r#""maintenanceEnabled""#,
            Self::MaintenanceMessage => r#""maintenanceMessage""#,
            Self::UpdatedAt => r#""updatedAt""#,
        }
    }
}

/// One source-ordered prepared update with no caller-controlled identifier.
#[derive(Clone, Debug, PartialEq)]
pub struct PreparedAdminContentUpdate {
    pub sql: String,
    pub fields: Vec<AdminContentUpdateField>,
    pub binds: Vec<AdminContentSqlBind>,
}

/// Exact announcement defaults plus one model-managed creation/update clock.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminAnnouncementCreateBind {
    pub defaults: AdminAnnouncement,
    pub created_updated_at_millis: i64,
}

/// Identify keyed transactions without widening either model boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminContentKeyedKind {
    Announcement,
    SiteControl,
}

/// Identify independently owned read and mutation transports.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminContentSqlTransportKind {
    AdminAnnouncements,
    AnnouncementMutation,
    SiteControlMutation,
}

/// Preserve every persistence failure phase without manufacturing a row.
#[derive(Debug, PartialEq)]
pub enum AdminContentSqlError<E> {
    NoncanonicalRequest,
    PublicContent(PublicContentSqlError<E>),
    Begin(E),
    Read(E),
    Create(E),
    ConflictMissing,
    Commit(E),
    AdminAnnouncements(E),
    AnnouncementUpdate(E),
    SiteControlUpdate(E),
}

/// Driver boundary for prepared owner content reads and instance updates.
pub trait AdminContentSqlTransport: Send + 'static {
    type Error: Send + 'static;
    type Transaction: Send;

    /// Begin one installed internal find-or-create transaction.
    fn begin_keyed(
        &mut self,
        kind: AdminContentKeyedKind,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// Select an announcement by its primary key in the requested transaction scope.
    fn select_announcement<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        request: AdminAnnouncementFindOrCreate,
    ) -> impl Future<Output = Result<Option<AdminAnnouncement>, Self::Error>> + Send + 'a;

    /// Insert exact announcement defaults or return None only for the primary-key race.
    fn insert_announcement<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: AdminAnnouncementCreateBind,
    ) -> impl Future<Output = Result<Option<AdminAnnouncement>, Self::Error>> + Send + 'a;

    /// Select the complete singleton JSON and fields needed for dirty comparison.
    fn select_site_control<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        request: PublicSiteControlReadOrCreate,
    ) -> impl Future<Output = Result<Option<AdminSiteControlStoredRow>, Self::Error>> + Send + 'a;

    /// Insert exact singleton defaults or return None only for the key race.
    fn insert_site_control<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: PublicSiteControlCreateBind,
    ) -> impl Future<Output = Result<Option<AdminSiteControlStoredRow>, Self::Error>> + Send + 'a;

    /// Commit the same internal transaction even after its body fails.
    fn commit_keyed(
        &mut self,
        kind: AdminContentKeyedKind,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Read every owner announcement without a publication filter.
    fn select_admin_announcements(
        &mut self,
        sql: &'static str,
        request: AdminAnnouncementRead,
    ) -> impl Future<Output = Result<Vec<AdminAnnouncement>, Self::Error>> + Send;

    /// Sample one model-managed update timestamp only for a dirty instance.
    fn sample_model_timestamp_millis(&mut self) -> i64;

    /// Execute one dirty announcement update and return the actual instance projection.
    fn execute_announcement_update(
        &mut self,
        prepared: PreparedAdminContentUpdate,
        projected: AdminAnnouncement,
    ) -> impl Future<Output = Result<AdminAnnouncement, Self::Error>> + Send;

    /// Execute one dirty singleton update and return the actual instance projection.
    fn execute_site_control_update(
        &mut self,
        prepared: PreparedAdminContentUpdate,
        projected: AdminSiteControlStoredRow,
    ) -> impl Future<Output = Result<AdminSiteControlStoredRow, Self::Error>> + Send;
}

/// Detached execution owner spanning public-content and owner-content tasks.
pub trait AdminContentSqlTaskOwner: Send {
    type Error: Send + 'static;
    type PublicTransport: PublicContentSqlTransport<Error = Self::Error> + 'static;
    type PublicOwner: PublicContentSqlTaskOwner<Transport = Self::PublicTransport> + Send + 'static;
    type AdminTransport: AdminContentSqlTransport<Error = Self::Error>;
    type Read<T: Send + 'static>: StartedPublicContentRead<Output = T, Error = AdminContentSqlError<Self::Error>>;

    /// Construct an independent owner for the actual public-content service.
    fn public_content_owner(&mut self) -> Self::PublicOwner;

    /// Obtain one transport capability for the exact owner-content branch.
    fn admin_transport(&mut self, kind: AdminContentSqlTransportKind) -> Self::AdminTransport;

    /// Transfer an operation to detached custody before returning its observer.
    fn issue<T: Send + 'static>(
        &mut self,
        operation: impl Future<Output = Result<T, AdminContentSqlError<Self::Error>>> + Send + 'static,
    ) -> Self::Read<T>;

    /// Generate one server-owned UUID before announcement validation.
    fn random_uuid(&mut self) -> String;
}

/// Announcement instance identity and its owning transport capability.
pub struct AdminAnnouncementSqlHandle<T> {
    transport: T,
    row: AdminAnnouncement,
}

/// Site-control instance identity, raw JSON, and its owning transport capability.
pub struct AdminSiteControlSqlHandle<T> {
    transport: T,
    row: AdminSiteControlStoredRow,
}

/// Concrete composition of the accepted service and prepared SQL owner.
pub struct AdminContentSqlEffects<O> {
    owner: O,
}

impl<O> AdminContentSqlEffects<O> {
    /// Retain one detached task and transport owner.
    pub fn new(owner: O) -> Self {
        Self { owner }
    }
}

impl<O: AdminContentSqlTaskOwner> AdminContentServiceEffects for AdminContentSqlEffects<O> {
    type Error = AdminContentSqlError<O::Error>;
    type PublicContentRead = O::Read<PublicContent>;
    type AdminAnnouncementRead = O::Read<Vec<AdminAnnouncement>>;
    type AnnouncementHandle = AdminAnnouncementSqlHandle<O::AdminTransport>;
    type SiteControlHandle = AdminSiteControlSqlHandle<O::AdminTransport>;

    /// Issue the actual public service before the independent owner query.
    fn start_public_content_read(&mut self) -> Self::PublicContentRead {
        let public_owner = self.owner.public_content_owner();
        let mut effects = PublicContentSqlEffects::new(public_owner);
        self.owner.issue(async move {
            read_public_content(&mut effects)
                .await
                .map_err(AdminContentSqlError::PublicContent)
        })
    }

    /// Issue the exact unfiltered owner announcement query.
    fn start_admin_announcements(
        &mut self,
        request: AdminAnnouncementRead,
    ) -> Self::AdminAnnouncementRead {
        // reject a detached query shape before acquiring a transport
        if request != ADMIN_ANNOUNCEMENT_READ {
            return self.owner.issue(std::future::ready(Err(
                AdminContentSqlError::NoncanonicalRequest,
            )));
        }
        let mut transport = self
            .owner
            .admin_transport(AdminContentSqlTransportKind::AdminAnnouncements);
        self.owner
            .issue(async move { load_admin_announcements(&mut transport, request).await })
    }

    /// Delegate UUID generation without moving it after validation.
    fn random_uuid(&mut self) -> String {
        self.owner.random_uuid()
    }

    /// Retain the transport and row returned by keyed find-or-create.
    fn find_or_create_announcement(
        &mut self,
        request: AdminAnnouncementFindOrCreate,
    ) -> impl Future<Output = Result<Self::AnnouncementHandle, Self::Error>> + Send {
        let mut transport = self
            .owner
            .admin_transport(AdminContentSqlTransportKind::AnnouncementMutation);
        async move {
            let row = load_admin_announcement(&mut transport, request).await?;
            Ok(AdminAnnouncementSqlHandle { transport, row })
        }
    }

    /// Update only dirty announcement fields on the retained transport.
    async fn update_announcement(
        &mut self,
        handle: Self::AnnouncementHandle,
        update: AdminAnnouncementUpdate,
    ) -> Result<AdminAnnouncement, Self::Error> {
        let AdminAnnouncementSqlHandle { mut transport, row } = handle;
        let Some(changes) = announcement_changes(row.clone(), update) else {
            return Ok(row);
        };
        let timestamp = transport.sample_model_timestamp_millis();
        let (prepared, projected) = prepare_announcement_update(changes, timestamp);
        transport
            .execute_announcement_update(prepared, projected)
            .await
            .map_err(AdminContentSqlError::AnnouncementUpdate)
    }

    /// Retain full singleton JSON and the transport returned by find-or-create.
    fn find_or_create_site_control(
        &mut self,
        request: PublicSiteControlReadOrCreate,
    ) -> impl Future<Output = Result<Self::SiteControlHandle, Self::Error>> + Send {
        let mut transport = self
            .owner
            .admin_transport(AdminContentSqlTransportKind::SiteControlMutation);
        async move {
            let row = load_admin_site_control(&mut transport, request).await?;
            Ok(AdminSiteControlSqlHandle { transport, row })
        }
    }

    /// Update only source-dirty singleton fields on the retained transport.
    async fn update_site_control(
        &mut self,
        handle: Self::SiteControlHandle,
        update: AdminSiteControlUpdate,
    ) -> Result<AdminSiteControlRow, Self::Error> {
        let AdminSiteControlSqlHandle { mut transport, row } = handle;
        let Some(changes) = site_control_changes(row.clone(), update) else {
            return Ok(project_site_control_row(&row));
        };
        let timestamp = transport.sample_model_timestamp_millis();
        let (prepared, projected) = prepare_site_control_update(changes, timestamp);
        let row = transport
            .execute_site_control_update(prepared, projected)
            .await
            .map_err(AdminContentSqlError::SiteControlUpdate)?;
        Ok(project_site_control_row(&row))
    }
}

/// Execute exact announcement find-or-create sequencing through the shared owner.
pub async fn load_admin_announcement<T: AdminContentSqlTransport>(
    transport: &mut T,
    request: AdminAnnouncementFindOrCreate,
) -> Result<AdminAnnouncement, AdminContentSqlError<T::Error>> {
    // prohibit a detached where/default primary key before beginning
    if request.id != request.defaults.id {
        return Err(AdminContentSqlError::NoncanonicalRequest);
    }
    let mut port = AnnouncementPort { transport, request };
    keyed_find_or_create(&mut port, ())
        .await
        .map_err(map_keyed_error)
}

/// Execute exact singleton find-or-create sequencing with full stored JSON.
pub async fn load_admin_site_control<T: AdminContentSqlTransport>(
    transport: &mut T,
    request: PublicSiteControlReadOrCreate,
) -> Result<AdminSiteControlStoredRow, AdminContentSqlError<T::Error>> {
    // retain the one accepted key and defaults before transaction admission
    if request != PUBLIC_SITE_CONTROL_READ_OR_CREATE {
        return Err(AdminContentSqlError::NoncanonicalRequest);
    }
    let mut port = SiteControlPort { transport, request };
    keyed_find_or_create(&mut port, ())
        .await
        .map_err(map_keyed_error)
}

/// Execute the exact unfiltered owner announcement read.
pub async fn load_admin_announcements<T: AdminContentSqlTransport>(
    transport: &mut T,
    request: AdminAnnouncementRead,
) -> Result<Vec<AdminAnnouncement>, AdminContentSqlError<T::Error>> {
    // reject any detached ordering before driver admission
    if request != ADMIN_ANNOUNCEMENT_READ {
        return Err(AdminContentSqlError::NoncanonicalRequest);
    }
    transport
        .select_admin_announcements(ADMIN_ANNOUNCEMENT_SELECT_ALL_SQL, request)
        .await
        .map_err(AdminContentSqlError::AdminAnnouncements)
}

/// Bind one announcement request to the generic transaction owner.
struct AnnouncementPort<'a, T> {
    transport: &'a mut T,
    request: AdminAnnouncementFindOrCreate,
}

impl<T: AdminContentSqlTransport> KeyedFindOrCreatePort for AnnouncementPort<'_, T> {
    type Request = ();
    type Row = AdminAnnouncement;
    type Error = T::Error;
    type Transaction = T::Transaction;

    /// Begin the announcement transaction.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.transport
            .begin_keyed(AdminContentKeyedKind::Announcement)
    }

    /// Select the exact primary key in the generic transaction scope.
    fn select<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        (): Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        self.transport.select_announcement(
            scope,
            ADMIN_ANNOUNCEMENT_SELECT_BY_ID_SQL,
            self.request.clone(),
        )
    }

    /// Sample creation time only after the initial read is absent.
    fn create<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        (): Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        let bind = AdminAnnouncementCreateBind {
            defaults: self.request.defaults.clone(),
            created_updated_at_millis: self.transport.sample_model_timestamp_millis(),
        };
        self.transport
            .insert_announcement(transaction, ADMIN_ANNOUNCEMENT_CREATE_SQL, bind)
    }

    /// Commit the announcement transaction under the shared finally rule.
    fn commit(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.transport
            .commit_keyed(AdminContentKeyedKind::Announcement, transaction)
    }
}

/// Bind the singleton request to the generic transaction owner.
struct SiteControlPort<'a, T> {
    transport: &'a mut T,
    request: PublicSiteControlReadOrCreate,
}

impl<T: AdminContentSqlTransport> KeyedFindOrCreatePort for SiteControlPort<'_, T> {
    type Request = ();
    type Row = AdminSiteControlStoredRow;
    type Error = T::Error;
    type Transaction = T::Transaction;

    /// Begin the singleton transaction.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.transport
            .begin_keyed(AdminContentKeyedKind::SiteControl)
    }

    /// Select full singleton JSON in the generic transaction scope.
    fn select<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        (): Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        self.transport
            .select_site_control(scope, PUBLIC_SITE_CONTROL_SELECT_SQL, self.request)
    }

    /// Reuse exact public singleton defaults after the absent initial read.
    fn create<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        (): Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        let bind = PublicSiteControlCreateBind {
            request: self.request,
            ads_enabled: false,
            created_updated_at_millis: self.transport.sample_model_timestamp_millis(),
        };
        self.transport
            .insert_site_control(transaction, PUBLIC_SITE_CONTROL_CREATE_SQL, bind)
    }

    /// Commit the singleton transaction under the shared finally rule.
    fn commit(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.transport
            .commit_keyed(AdminContentKeyedKind::SiteControl, transaction)
    }
}

/// Convert the shared keyed phases to the admin SQL error vocabulary.
fn map_keyed_error<E>(error: KeyedFindOrCreateError<E>) -> AdminContentSqlError<E> {
    match error {
        KeyedFindOrCreateError::Begin(error) => AdminContentSqlError::Begin(error),
        KeyedFindOrCreateError::Read(error) => AdminContentSqlError::Read(error),
        KeyedFindOrCreateError::Create(error) => AdminContentSqlError::Create(error),
        KeyedFindOrCreateError::ConflictMissing => AdminContentSqlError::ConflictMissing,
        KeyedFindOrCreateError::Commit(error) => AdminContentSqlError::Commit(error),
    }
}

/// Source-ordered dirty announcement fields plus their projected instance.
struct AnnouncementChanges {
    projected: AdminAnnouncement,
    values: Vec<(AdminContentUpdateField, AdminContentSqlBind)>,
}

/// Compare only fields passed to Announcement.update.
fn announcement_changes(
    mut current: AdminAnnouncement,
    update: AdminAnnouncementUpdate,
) -> Option<AnnouncementChanges> {
    let mut values = Vec::with_capacity(3);
    // preserve source object key order for each dirty field
    if current.body != update.body {
        current.body = update.body;
        values.push((
            AdminContentUpdateField::AnnouncementBody,
            AdminContentSqlBind::Text(current.body.clone()),
        ));
    }
    // preserve no-op boolean behavior
    if current.published != update.published {
        current.published = update.published;
        values.push((
            AdminContentUpdateField::AnnouncementPublished,
            AdminContentSqlBind::Boolean(current.published),
        ));
    }
    // preserve no-op title behavior
    if current.title != update.title {
        current.title = update.title;
        values.push((
            AdminContentUpdateField::AnnouncementTitle,
            AdminContentSqlBind::Text(current.title.clone()),
        ));
    }
    // Sequelize skips SQL and timestamp mutation when no passed field is dirty
    if values.is_empty() {
        return None;
    }
    Some(AnnouncementChanges {
        projected: current,
        values,
    })
}

/// Build exact source-ordered announcement SQL after dirty comparison.
fn prepare_announcement_update(
    changes: AnnouncementChanges,
    timestamp_millis: i64,
) -> (PreparedAdminContentUpdate, AdminAnnouncement) {
    let key = AdminContentSqlBind::Uuid(changes.projected.id.clone());
    let prepared = prepare_update("Announcements", "id", changes.values, timestamp_millis, key);
    (prepared, changes.projected)
}

/// Source-ordered dirty singleton fields plus their projected instance.
struct SiteControlChanges {
    projected: AdminSiteControlStoredRow,
    values: Vec<(AdminContentUpdateField, AdminContentSqlBind)>,
}

/// Compare exactly the fields supplied by one focused SiteControl.update call.
fn site_control_changes(
    mut current: AdminSiteControlStoredRow,
    update: AdminSiteControlUpdate,
) -> Option<SiteControlChanges> {
    let mut values = Vec::with_capacity(5);
    match update {
        AdminSiteControlUpdate::CrawlerPolicy(policy) => {
            apply_crawler_policy(&mut current, policy, &mut values);
        }
        AdminSiteControlUpdate::LeaderboardDiscovery(discovery) => {
            apply_bool(
                &mut current.leaderboard_indexing_enabled,
                discovery.indexing_enabled,
                AdminContentUpdateField::LeaderboardIndexingEnabled,
                &mut values,
            );
            apply_bool(
                &mut current.leaderboard_sharing_enabled,
                discovery.sharing_enabled,
                AdminContentUpdateField::LeaderboardSharingEnabled,
                &mut values,
            );
        }
        AdminSiteControlUpdate::Maintenance(maintenance) => {
            apply_bool(
                &mut current.maintenance_enabled,
                maintenance.enabled,
                AdminContentUpdateField::MaintenanceEnabled,
                &mut values,
            );
            apply_text(
                &mut current.maintenance_message,
                maintenance.message,
                AdminContentUpdateField::MaintenanceMessage,
                &mut values,
            );
        }
        AdminSiteControlUpdate::SiteSettings(settings) => {
            apply_crawler_policy(&mut current, settings.crawler_policy, &mut values);
            apply_bool(
                &mut current.leaderboard_indexing_enabled,
                settings.leaderboard_indexing_enabled,
                AdminContentUpdateField::LeaderboardIndexingEnabled,
                &mut values,
            );
            apply_bool(
                &mut current.leaderboard_sharing_enabled,
                settings.leaderboard_sharing_enabled,
                AdminContentUpdateField::LeaderboardSharingEnabled,
                &mut values,
            );
            apply_bool(
                &mut current.maintenance_enabled,
                settings.maintenance.enabled,
                AdminContentUpdateField::MaintenanceEnabled,
                &mut values,
            );
            apply_text(
                &mut current.maintenance_message,
                settings.maintenance.message,
                AdminContentUpdateField::MaintenanceMessage,
                &mut values,
            );
        }
    }
    // preserve the installed no-op return without a clock or update query
    if values.is_empty() {
        return None;
    }
    Some(SiteControlChanges {
        projected: current,
        values,
    })
}

/// Compare full stored crawler JSON before replacing the instance value.
fn apply_crawler_policy(
    current: &mut AdminSiteControlStoredRow,
    policy: CrawlerPolicy,
    values: &mut Vec<(AdminContentUpdateField, AdminContentSqlBind)>,
) {
    // object extras, missing fields, and path order remain dirty like Sequelize
    if crawler_policy_json_matches(&current.crawler_policy, &policy) {
        return;
    }
    current.crawler_policy = crawler_policy_json(&policy);
    values.push((
        AdminContentUpdateField::CrawlerPolicy,
        AdminContentSqlBind::CrawlerPolicy(policy),
    ));
}

/// Apply one source boolean only when its current instance value differs.
fn apply_bool(
    current: &mut bool,
    requested: bool,
    field: AdminContentUpdateField,
    values: &mut Vec<(AdminContentUpdateField, AdminContentSqlBind)>,
) {
    // an equal primitive is not dirty
    if *current == requested {
        return;
    }
    *current = requested;
    values.push((field, AdminContentSqlBind::Boolean(requested)));
}

/// Apply one source string only when its current instance value differs.
fn apply_text(
    current: &mut String,
    requested: String,
    field: AdminContentUpdateField,
    values: &mut Vec<(AdminContentUpdateField, AdminContentSqlBind)>,
) {
    // an equal string is not dirty
    if *current == requested {
        return;
    }
    *current = requested;
    values.push((field, AdminContentSqlBind::Text(current.clone())));
}

/// Build exact source-ordered singleton SQL after dirty comparison.
fn prepare_site_control_update(
    changes: SiteControlChanges,
    timestamp_millis: i64,
) -> (PreparedAdminContentUpdate, AdminSiteControlStoredRow) {
    let prepared = prepare_update(
        "SiteControls",
        "key",
        changes.values,
        timestamp_millis,
        AdminContentSqlBind::Text("public".into()),
    );
    (prepared, changes.projected)
}

/// Build one allowlisted dynamic prepared statement with contiguous bind indexes.
fn prepare_update(
    table: &'static str,
    key_column: &'static str,
    values: Vec<(AdminContentUpdateField, AdminContentSqlBind)>,
    timestamp_millis: i64,
    key: AdminContentSqlBind,
) -> PreparedAdminContentUpdate {
    let mut sql = String::with_capacity(192);
    sql.push_str("UPDATE \"");
    sql.push_str(table);
    sql.push_str("\" SET ");
    let mut fields = Vec::with_capacity(values.len() + 1);
    let mut binds = Vec::with_capacity(values.len() + 2);
    // identifiers come only from the closed update-field vocabulary
    for (index, (field, value)) in values.into_iter().enumerate() {
        // separate assignments exactly like the installed generator
        if index > 0 {
            sql.push(',');
        }
        sql.push_str(field.quoted_column());
        sql.push_str("=$");
        sql.push_str(&(index + 1).to_string());
        fields.push(field);
        binds.push(value);
    }
    let timestamp_index = binds.len() + 1;
    sql.push(',');
    sql.push_str(AdminContentUpdateField::UpdatedAt.quoted_column());
    sql.push_str("=$");
    sql.push_str(&timestamp_index.to_string());
    fields.push(AdminContentUpdateField::UpdatedAt);
    binds.push(AdminContentSqlBind::TimestampMillis(timestamp_millis));
    let key_index = binds.len() + 1;
    sql.push_str(" WHERE \"");
    sql.push_str(key_column);
    sql.push_str("\" = $");
    sql.push_str(&key_index.to_string());
    binds.push(key);
    PreparedAdminContentUpdate { sql, fields, binds }
}

/// Represent one validated policy as exact source JSON.
fn crawler_policy_json(policy: &CrawlerPolicy) -> AdminStoredJsonValue {
    AdminStoredJsonValue::Object(vec![
        (
            "aiCrawlers".into(),
            AdminStoredJsonValue::String(policy.ai_crawlers.as_str().into()),
        ),
        (
            "disallowPaths".into(),
            AdminStoredJsonValue::Array(
                policy
                    .disallow_paths
                    .iter()
                    .cloned()
                    .map(AdminStoredJsonValue::String)
                    .collect(),
            ),
        ),
    ])
}

/// Match Lodash deep equality for the closed requested crawler-policy shape.
fn crawler_policy_json_matches(stored: &AdminStoredJsonValue, policy: &CrawlerPolicy) -> bool {
    let AdminStoredJsonValue::Object(fields) = stored else {
        return false;
    };
    // the requested object has exactly these two enumerable keys
    if fields.len() != 2 {
        return false;
    }
    let Some(AdminStoredJsonValue::String(ai_crawlers)) = unique_json_field(fields, "aiCrawlers")
    else {
        return false;
    };
    let Some(AdminStoredJsonValue::Array(paths)) = unique_json_field(fields, "disallowPaths")
    else {
        return false;
    };
    // arrays remain ordered under Sequelize deep comparison
    if paths.len() != policy.disallow_paths.len() {
        return false;
    }
    ai_crawlers == policy.ai_crawlers.as_str()
        && paths
            .iter()
            .zip(&policy.disallow_paths)
            .all(|(stored, requested)| {
                matches!(stored, AdminStoredJsonValue::String(value) if value == requested)
            })
}

/// Project full stored JSON into the accepted service's current public parser shape.
fn project_site_control_row(stored: &AdminSiteControlStoredRow) -> AdminSiteControlRow {
    AdminSiteControlRow {
        crawler_policy: project_stored_crawler_policy(&stored.crawler_policy),
        leaderboard_indexing_enabled: stored.leaderboard_indexing_enabled,
        leaderboard_sharing_enabled: stored.leaderboard_sharing_enabled,
        maintenance_enabled: stored.maintenance_enabled,
        maintenance_message: stored.maintenance_message.clone(),
    }
}

/// Preserve wrong JSON types as absent or invalid entries for shared normalization.
fn project_stored_crawler_policy(value: &AdminStoredJsonValue) -> StoredCrawlerPolicy {
    let AdminStoredJsonValue::Object(fields) = value else {
        return StoredCrawlerPolicy::default();
    };
    let ai_crawlers = match unique_json_field(fields, "aiCrawlers") {
        Some(AdminStoredJsonValue::String(value)) => Some(value.clone()),
        _ => None,
    };
    let disallow_paths = match unique_json_field(fields, "disallowPaths") {
        Some(AdminStoredJsonValue::Array(values)) => Some(
            values
                .iter()
                .map(|value| match value {
                    AdminStoredJsonValue::String(value) => Some(value.clone()),
                    _ => None,
                })
                .collect(),
        ),
        _ => None,
    };
    StoredCrawlerPolicy {
        ai_crawlers,
        disallow_paths,
    }
}

/// Return one unique object field regardless of stored JSONB key order.
fn unique_json_field<'a>(
    fields: &'a [(String, AdminStoredJsonValue)],
    name: &str,
) -> Option<&'a AdminStoredJsonValue> {
    let mut found = None;
    // reject duplicate adapter keys even though PostgreSQL JSONB cannot retain them
    for (key, value) in fields {
        // skip every unrelated object field
        if key != name {
            continue;
        }
        // refuse an impossible duplicate rather than guessing JSON parse order
        if found.replace(value).is_some() {
            return None;
        }
    }
    found
}

#[cfg(test)]
#[path = "admin_content_sql_tests.rs"]
mod tests;
