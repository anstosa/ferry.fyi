//! Bind the validated owner content service to fixed PostgreSQL statements.

use super::{
    content_sql,
    postgres::{Pool, ReadinessDatabase},
};
use bytes::{BufMut, BytesMut};
use ferry_application::api::{
    admin_content_policy::{AdminAnnouncement, CrawlerPolicy},
    admin_content_service::{
        AdminAnnouncementFindOrCreate, AdminAnnouncementRead, AdminAnnouncementUpdate,
        AdminContentServiceEffects, AdminSiteControlRow, AdminSiteControlUpdate,
    },
    public_content_read::{
        PUBLIC_SITE_CONTROL_READ_OR_CREATE, PublicContent, PublicSiteControlReadOrCreate,
        StartedPublicContentRead, StoredCrawlerPolicy, read_public_content,
    },
};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Value as JsonValue, json};
use std::{error::Error, sync::Arc, time::Duration};
use tokio::{task::JoinHandle, time::Instant};
use tokio_postgres::{
    Row,
    types::{FromSql, IsNull, ToSql, Type, to_sql_checked},
};

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);

/// private content persistence failure
#[derive(Clone, Copy, Debug)]
pub(super) struct DatabaseError;

struct Inner {
    admin: Pool,
    public: Arc<content_sql::Database>,
}

/// retained content pools shared by request-local validated services
pub(super) struct AdminContentDatabase(Arc<Inner>);

impl AdminContentDatabase {
    /// construct independent public and private content capacity
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self(Arc::new(Inner {
            admin: database.pool(4),
            public: content_sql::Database::new(database),
        }))
    }

    /// create one request-local service capability
    pub(super) fn service(&self) -> Service {
        Service(Arc::clone(&self.0))
    }

    /// drain public tasks before closing the private pool
    pub(super) async fn close(&self) {
        futures_util::future::join(self.0.admin.close(), self.0.public.close()).await;
    }
}

/// one request-local implementation of the validated content service effects
pub(super) struct Service(Arc<Inner>);

/// detached read observer whose task continues if HTTP settlement is dropped
pub(super) struct Started<T>(JoinHandle<Result<T, DatabaseError>>);

impl<T: Send + 'static> StartedPublicContentRead for Started<T> {
    type Output = T;
    type Error = DatabaseError;

    /// observe the already-started bounded task
    async fn settle(self) -> Result<T, DatabaseError> {
        self.0.await.map_err(|_| DatabaseError)?
    }
}

/// retained announcement identity and loaded fields
pub(super) struct AnnouncementHandle {
    id: String,
    row: AdminAnnouncement,
}

/// retained singleton raw JSON and loaded fields
pub(super) struct SiteControlHandle {
    row: SiteControlStored,
}

#[derive(Clone)]
struct SiteControlStored {
    crawler_policy: JsonValue,
    leaderboard_indexing_enabled: bool,
    leaderboard_sharing_enabled: bool,
    maintenance_enabled: bool,
    maintenance_message: String,
}

impl AdminContentServiceEffects for Service {
    type Error = DatabaseError;
    type PublicContentRead = Started<PublicContent>;
    type AdminAnnouncementRead = Started<Vec<AdminAnnouncement>>;
    type AnnouncementHandle = AnnouncementHandle;
    type SiteControlHandle = SiteControlHandle;

    /// start the existing public content service under detached custody
    fn start_public_content_read(&mut self) -> Self::PublicContentRead {
        let database = Arc::clone(&self.0.public);
        Started(tokio::spawn(async move {
            tokio::time::timeout(OPERATION_LIMIT, async {
                read_public_content(&mut database.effects())
                    .await
                    .map_err(|_| DatabaseError)
            })
            .await
            .map_err(|_| DatabaseError)?
        }))
    }

    /// start the exact unfiltered owner announcement read
    fn start_admin_announcements(
        &mut self,
        _request: AdminAnnouncementRead,
    ) -> Self::AdminAnnouncementRead {
        let database = Arc::clone(&self.0);
        Started(tokio::spawn(async move {
            let deadline = Instant::now() + OPERATION_LIMIT;
            let lease = database.admin.checkout().await.ok_or(DatabaseError)?;
            let rows = lease
                .bounded(
                    deadline,
                    lease.client().query(
                        r#"SELECT "body",id::text,"published","title" FROM "Announcements" ORDER BY "updatedAt" DESC,"id" ASC"#,
                        &[],
                    ),
                )
                .await
                .map_err(|_| DatabaseError)?;
            database.admin.release(lease);
            Ok(rows.into_iter().map(announcement).collect())
        }))
    }

    /// generate one cryptographically random UUID v4
    fn random_uuid(&mut self) -> String {
        let mut bytes = [0_u8; 16];
        // an unavailable system RNG returns an invalid identifier and fails in SQL
        if SystemRandom::new().fill(&mut bytes).is_err() {
            return String::new();
        }
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        format!(
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            bytes[0],
            bytes[1],
            bytes[2],
            bytes[3],
            bytes[4],
            bytes[5],
            bytes[6],
            bytes[7],
            bytes[8],
            bytes[9],
            bytes[10],
            bytes[11],
            bytes[12],
            bytes[13],
            bytes[14],
            bytes[15]
        )
    }

    /// find or create one exact UUID announcement
    async fn find_or_create_announcement(
        &mut self,
        request: AdminAnnouncementFindOrCreate,
    ) -> Result<Self::AnnouncementHandle, Self::Error> {
        // prevent route and default identities from crossing
        if request.id != request.defaults.id {
            return Err(DatabaseError);
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.admin.checkout().await.ok_or(DatabaseError)?;
        lease
            .bounded(
                deadline,
                lease.client().execute(
                    r#"INSERT INTO "Announcements" ("id","title","body","published","createdAt","updatedAt") VALUES ($1::text::uuid,$2,$3,$4,NOW(),NOW()) ON CONFLICT ("id") DO NOTHING"#,
                    &[&request.id, &request.defaults.title, &request.defaults.body, &request.defaults.published],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        let row = lease
            .bounded(
                deadline,
                lease.client().query_one(
                    r#"SELECT "body",id::text,"published","title" FROM "Announcements" WHERE "id"=$1::text::uuid"#,
                    &[&request.id],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        self.0.admin.release(lease);
        Ok(AnnouncementHandle {
            id: request.id,
            row: announcement(row),
        })
    }

    /// update only an actually changed retained announcement
    async fn update_announcement(
        &mut self,
        handle: Self::AnnouncementHandle,
        update: AdminAnnouncementUpdate,
    ) -> Result<AdminAnnouncement, Self::Error> {
        // preserve timestamps and avoid a write for an exact no-op
        if handle.row.body == update.body
            && handle.row.published == update.published
            && handle.row.title == update.title
        {
            return Ok(handle.row);
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.admin.checkout().await.ok_or(DatabaseError)?;
        let row = lease
            .bounded(
                deadline,
                lease.client().query_one(
                    r#"UPDATE "Announcements" SET "body"=$1,"published"=$2,"title"=$3,"updatedAt"=NOW() WHERE "id"=$4::text::uuid RETURNING "body",id::text,"published","title""#,
                    &[&update.body, &update.published, &update.title, &handle.id],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        self.0.admin.release(lease);
        Ok(announcement(row))
    }

    /// find or create the exact public singleton
    async fn find_or_create_site_control(
        &mut self,
        request: PublicSiteControlReadOrCreate,
    ) -> Result<Self::SiteControlHandle, Self::Error> {
        // accept only the source singleton key and defaults
        if request != PUBLIC_SITE_CONTROL_READ_OR_CREATE {
            return Err(DatabaseError);
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.admin.checkout().await.ok_or(DatabaseError)?;
        lease
            .bounded(
                deadline,
                lease.client().execute(
                    r#"INSERT INTO "SiteControls" ("key","maintenanceEnabled","maintenanceMessage","leaderboardIndexingEnabled","leaderboardSharingEnabled","crawlerPolicy","createdAt","updatedAt") VALUES ('public',FALSE,'',TRUE,TRUE,'{}'::jsonb,NOW(),NOW()) ON CONFLICT ("key") DO NOTHING"#,
                    &[],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        let row = lease
            .bounded(deadline, lease.client().query_one(SITE_SELECT, &[]))
            .await
            .map_err(|_| DatabaseError)?;
        self.0.admin.release(lease);
        Ok(SiteControlHandle {
            row: site_control(row),
        })
    }

    /// update one validated singleton field group and return actual stored fields
    async fn update_site_control(
        &mut self,
        handle: Self::SiteControlHandle,
        update: AdminSiteControlUpdate,
    ) -> Result<AdminSiteControlRow, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.admin.checkout().await.ok_or(DatabaseError)?;
        let row = match update {
            AdminSiteControlUpdate::CrawlerPolicy(policy) => {
                let stored = crawler_json(&policy);
                // retain the loaded singleton when its raw JSON is already equal
                if handle.row.crawler_policy == stored {
                    self.0.admin.release(lease);
                    return Ok(project_site_control(handle.row));
                }
                let stored = StoredJson(stored);
                lease
                    .bounded(
                        deadline,
                        lease.client().query_one(
                            r#"UPDATE "SiteControls" SET "crawlerPolicy"=$1,"updatedAt"=NOW() WHERE "key"='public' RETURNING "crawlerPolicy","leaderboardIndexingEnabled","leaderboardSharingEnabled","maintenanceEnabled","maintenanceMessage""#,
                            &[&stored],
                        ),
                    )
                    .await
            }
            AdminSiteControlUpdate::LeaderboardDiscovery(discovery) => {
                // retain the singleton when both booleans are unchanged
                if handle.row.leaderboard_indexing_enabled == discovery.indexing_enabled
                    && handle.row.leaderboard_sharing_enabled == discovery.sharing_enabled
                {
                    self.0.admin.release(lease);
                    return Ok(project_site_control(handle.row));
                }
                lease
                    .bounded(
                        deadline,
                        lease.client().query_one(
                            r#"UPDATE "SiteControls" SET "leaderboardIndexingEnabled"=$1,"leaderboardSharingEnabled"=$2,"updatedAt"=NOW() WHERE "key"='public' RETURNING "crawlerPolicy","leaderboardIndexingEnabled","leaderboardSharingEnabled","maintenanceEnabled","maintenanceMessage""#,
                            &[&discovery.indexing_enabled, &discovery.sharing_enabled],
                        ),
                    )
                    .await
            }
            AdminSiteControlUpdate::Maintenance(maintenance) => {
                // retain the singleton when both banner fields are unchanged
                if handle.row.maintenance_enabled == maintenance.enabled
                    && handle.row.maintenance_message == maintenance.message
                {
                    self.0.admin.release(lease);
                    return Ok(project_site_control(handle.row));
                }
                lease
                    .bounded(
                        deadline,
                        lease.client().query_one(
                            r#"UPDATE "SiteControls" SET "maintenanceEnabled"=$1,"maintenanceMessage"=$2,"updatedAt"=NOW() WHERE "key"='public' RETURNING "crawlerPolicy","leaderboardIndexingEnabled","leaderboardSharingEnabled","maintenanceEnabled","maintenanceMessage""#,
                            &[&maintenance.enabled, &maintenance.message],
                        ),
                    )
                    .await
            }
            AdminSiteControlUpdate::SiteSettings(settings) => {
                let stored = crawler_json(&settings.crawler_policy);
                // retain the singleton when every combined field is unchanged
                if handle.row.crawler_policy == stored
                    && handle.row.leaderboard_indexing_enabled
                        == settings.leaderboard_indexing_enabled
                    && handle.row.leaderboard_sharing_enabled
                        == settings.leaderboard_sharing_enabled
                    && handle.row.maintenance_enabled == settings.maintenance.enabled
                    && handle.row.maintenance_message == settings.maintenance.message
                {
                    self.0.admin.release(lease);
                    return Ok(project_site_control(handle.row));
                }
                let stored = StoredJson(stored);
                lease
                    .bounded(
                        deadline,
                        lease.client().query_one(
                            r#"UPDATE "SiteControls" SET "crawlerPolicy"=$1,"leaderboardIndexingEnabled"=$2,"leaderboardSharingEnabled"=$3,"maintenanceEnabled"=$4,"maintenanceMessage"=$5,"updatedAt"=NOW() WHERE "key"='public' RETURNING "crawlerPolicy","leaderboardIndexingEnabled","leaderboardSharingEnabled","maintenanceEnabled","maintenanceMessage""#,
                            &[&stored, &settings.leaderboard_indexing_enabled, &settings.leaderboard_sharing_enabled, &settings.maintenance.enabled, &settings.maintenance.message],
                        ),
                    )
                    .await
            }
        }
        .map_err(|_| DatabaseError)?;
        self.0.admin.release(lease);
        Ok(project_site_control(site_control(row)))
    }
}

const SITE_SELECT: &str = r#"SELECT "crawlerPolicy","leaderboardIndexingEnabled","leaderboardSharingEnabled","maintenanceEnabled","maintenanceMessage" FROM "SiteControls" WHERE "key"='public'"#;

/// project one fixed announcement row
fn announcement(row: Row) -> AdminAnnouncement {
    AdminAnnouncement {
        body: row.get(0),
        id: row.get(1),
        published: row.get(2),
        title: row.get(3),
    }
}

/// project one fixed site-control row while retaining raw JSON
fn site_control(row: Row) -> SiteControlStored {
    SiteControlStored {
        crawler_policy: row.get::<_, StoredJson>(0).0,
        leaderboard_indexing_enabled: row.get(1),
        leaderboard_sharing_enabled: row.get(2),
        maintenance_enabled: row.get(3),
        maintenance_message: row.get(4),
    }
}

/// project the stored singleton into the existing service row
fn project_site_control(row: SiteControlStored) -> AdminSiteControlRow {
    AdminSiteControlRow {
        crawler_policy: stored_crawler_policy(&row.crawler_policy),
        leaderboard_indexing_enabled: row.leaderboard_indexing_enabled,
        leaderboard_sharing_enabled: row.leaderboard_sharing_enabled,
        maintenance_enabled: row.maintenance_enabled,
        maintenance_message: row.maintenance_message,
    }
}

/// preserve only the stored crawler object fields understood by the service
fn stored_crawler_policy(value: &JsonValue) -> StoredCrawlerPolicy {
    let Some(object) = value.as_object() else {
        return StoredCrawlerPolicy::default();
    };
    let ai_crawlers = object
        .get("aiCrawlers")
        .and_then(JsonValue::as_str)
        .map(str::to_owned);
    let disallow_paths = object
        .get("disallowPaths")
        .and_then(JsonValue::as_array)
        .map(|values| {
            values
                .iter()
                .map(|value| value.as_str().map(str::to_owned))
                .collect()
        });
    StoredCrawlerPolicy {
        ai_crawlers,
        disallow_paths,
    }
}

/// serialize one already validated crawler policy
fn crawler_json(policy: &CrawlerPolicy) -> JsonValue {
    json!({
        "aiCrawlers": policy.ai_crawlers.as_str(),
        "disallowPaths": policy.disallow_paths,
    })
}

/// exact JSONB wire value
#[derive(Debug)]
struct StoredJson(JsonValue);

impl ToSql for StoredJson {
    /// encode PostgreSQL JSONB version one followed by canonical JSON bytes
    fn to_sql(
        &self,
        ty: &Type,
        output: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        if *ty != Type::JSONB {
            return Err("expected jsonb".into());
        }
        output.put_u8(1);
        serde_json::to_writer(output.writer(), &self.0)?;
        Ok(IsNull::No)
    }

    /// accept only JSONB binds
    fn accepts(ty: &Type) -> bool {
        *ty == Type::JSONB
    }

    to_sql_checked!();
}

impl<'a> FromSql<'a> for StoredJson {
    /// decode only the installed JSONB version
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        if *ty != Type::JSONB || raw.first() != Some(&1) {
            return Err("invalid jsonb".into());
        }
        Ok(Self(serde_json::from_slice(&raw[1..])?))
    }

    /// accept only JSONB rows
    fn accepts(ty: &Type) -> bool {
        *ty == Type::JSONB
    }
}
