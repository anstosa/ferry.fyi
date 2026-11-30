use std::{
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::api::{
    admin_content_policy::{AdminContentObject, CrawlerAccess},
    admin_content_service::{
        create_admin_announcement, get_admin_content, save_admin_announcement,
        save_admin_site_settings,
    },
    public_content_read::{
        PUBLIC_ANNOUNCEMENT_READ, PublicAnnouncement, PublicAnnouncementRead, PublicSiteControlRow,
    },
};
use crate::http::admin_typed_confirmation::AdminConfirmationJsonValue as Json;

/// One immediately settled detached observation receipt.
struct Receipt<T, E>(Option<Result<T, E>>);

impl<T: Send, E: Send> StartedPublicContentRead for Receipt<T, E> {
    type Output = T;
    type Error = E;

    /// Return the already owned completion without changing operation custody.
    fn settle(mut self) -> impl Future<Output = Result<T, E>> + Send {
        ready(self.0.take().expect("single receipt settlement"))
    }
}

/// Poll one fixture future that must settle without a runtime.
fn run<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture future unexpectedly pending"),
    }
}

#[derive(Default)]
struct State {
    announcement_exists: bool,
    site_exists: bool,
    clock_reads: usize,
    calls: Vec<String>,
    announcement_updates: Vec<PreparedAdminContentUpdate>,
    site_updates: Vec<PreparedAdminContentUpdate>,
    announcement: Option<AdminAnnouncement>,
    site: Option<AdminSiteControlStoredRow>,
}

/// One inert transport that records exact plans without a database.
#[derive(Clone)]
struct Transport {
    state: Arc<Mutex<State>>,
    kind: &'static str,
}

impl Transport {
    /// Create one branch-specific view of shared model state.
    fn new(state: Arc<Mutex<State>>, kind: &'static str) -> Self {
        Self { state, kind }
    }
}

impl AdminContentSqlTransport for Transport {
    type Error = &'static str;
    type Transaction = u8;

    /// Record the keyed model before returning one inert transaction.
    fn begin_keyed(
        &mut self,
        kind: AdminContentKeyedKind,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.state
            .lock()
            .expect("fixture state")
            .calls
            .push(format!("{}:begin:{kind:?}", self.kind));
        ready(Ok(7))
    }

    /// Return the current announcement in either exact scope.
    fn select_announcement<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        request: AdminAnnouncementFindOrCreate,
    ) -> impl Future<Output = Result<Option<AdminAnnouncement>, Self::Error>> + Send + 'a {
        assert_eq!(sql, ADMIN_ANNOUNCEMENT_SELECT_BY_ID_SQL);
        assert_eq!(request.id, request.defaults.id);
        let scope = match scope {
            KeyedReadScope::Inside(transaction) => {
                assert_eq!(*transaction, 7);
                "inside"
            }
            KeyedReadScope::Outside => "outside",
        };
        let mut state = self.state.lock().expect("fixture state");
        state
            .calls
            .push(format!("{}:announcement:{scope}", self.kind));
        ready(Ok(state.announcement_exists.then(|| {
            state.announcement.clone().expect("existing announcement")
        })))
    }

    /// Insert exact defaults and retain the resulting instance row.
    fn insert_announcement<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: AdminAnnouncementCreateBind,
    ) -> impl Future<Output = Result<Option<AdminAnnouncement>, Self::Error>> + Send + 'a {
        assert_eq!(*transaction, 7);
        assert_eq!(sql, ADMIN_ANNOUNCEMENT_CREATE_SQL);
        assert_eq!(bind.created_updated_at_millis, 1_775_000_000_000);
        let mut state = self.state.lock().expect("fixture state");
        state
            .calls
            .push(format!("{}:announcement:create", self.kind));
        state.announcement_exists = true;
        state.announcement = Some(bind.defaults.clone());
        ready(Ok(Some(bind.defaults)))
    }

    /// Return the full raw singleton row in either exact scope.
    fn select_site_control<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        request: PublicSiteControlReadOrCreate,
    ) -> impl Future<Output = Result<Option<AdminSiteControlStoredRow>, Self::Error>> + Send + 'a
    {
        assert_eq!(sql, PUBLIC_SITE_CONTROL_SELECT_SQL);
        assert_eq!(request, PUBLIC_SITE_CONTROL_READ_OR_CREATE);
        let scope = match scope {
            KeyedReadScope::Inside(transaction) => {
                assert_eq!(*transaction, 7);
                "inside"
            }
            KeyedReadScope::Outside => "outside",
        };
        let mut state = self.state.lock().expect("fixture state");
        state.calls.push(format!("{}:site:{scope}", self.kind));
        ready(Ok(state
            .site_exists
            .then(|| state.site.clone().expect("existing site"))))
    }

    /// Insert exact shared singleton defaults and retain full JSON.
    fn insert_site_control<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: PublicSiteControlCreateBind,
    ) -> impl Future<Output = Result<Option<AdminSiteControlStoredRow>, Self::Error>> + Send + 'a
    {
        assert_eq!(*transaction, 7);
        assert_eq!(sql, PUBLIC_SITE_CONTROL_CREATE_SQL);
        assert_eq!(bind.request, PUBLIC_SITE_CONTROL_READ_OR_CREATE);
        assert!(!bind.ads_enabled);
        assert_eq!(bind.created_updated_at_millis, 1_775_000_000_000);
        let row = default_site();
        let mut state = self.state.lock().expect("fixture state");
        state.calls.push(format!("{}:site:create", self.kind));
        state.site_exists = true;
        state.site = Some(row.clone());
        ready(Ok(Some(row)))
    }

    /// Record the source finally commit.
    fn commit_keyed(
        &mut self,
        kind: AdminContentKeyedKind,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(transaction, 7);
        self.state
            .lock()
            .expect("fixture state")
            .calls
            .push(format!("{}:commit:{kind:?}", self.kind));
        ready(Ok(()))
    }

    /// Return owner announcements in the source database order.
    fn select_admin_announcements(
        &mut self,
        sql: &'static str,
        request: AdminAnnouncementRead,
    ) -> impl Future<Output = Result<Vec<AdminAnnouncement>, Self::Error>> + Send {
        assert_eq!(sql, ADMIN_ANNOUNCEMENT_SELECT_ALL_SQL);
        assert_eq!(request, ADMIN_ANNOUNCEMENT_READ);
        self.state
            .lock()
            .expect("fixture state")
            .calls
            .push(format!("{}:admin-read", self.kind));
        ready(Ok(vec![admin_announcement()]))
    }

    /// Return one deterministic clock and count every sample.
    fn sample_model_timestamp_millis(&mut self) -> i64 {
        let mut state = self.state.lock().expect("fixture state");
        state.clock_reads += 1;
        1_775_000_000_000
    }

    /// Capture the prepared update and return its projected live instance.
    fn execute_announcement_update(
        &mut self,
        prepared: PreparedAdminContentUpdate,
        projected: AdminAnnouncement,
    ) -> impl Future<Output = Result<AdminAnnouncement, Self::Error>> + Send {
        let mut state = self.state.lock().expect("fixture state");
        state.announcement_updates.push(prepared);
        state.announcement = Some(projected.clone());
        ready(Ok(projected))
    }

    /// Capture the prepared update and return its projected live singleton.
    fn execute_site_control_update(
        &mut self,
        prepared: PreparedAdminContentUpdate,
        projected: AdminSiteControlStoredRow,
    ) -> impl Future<Output = Result<AdminSiteControlStoredRow, Self::Error>> + Send {
        let mut state = self.state.lock().expect("fixture state");
        state.site_updates.push(prepared);
        state.site = Some(projected.clone());
        ready(Ok(projected))
    }
}

impl PublicContentSqlTransport for Transport {
    type Error = &'static str;
    type Transaction = u8;

    /// Start one inert public singleton transaction.
    fn begin_site_control(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        ready(Ok(9))
    }

    /// Return the normalized public singleton projection.
    fn select_site_control<'a>(
        &'a mut self,
        scope: super::super::public_content_sql::PublicSiteControlReadScope<'a, Self::Transaction>,
        sql: &'static str,
        request: PublicSiteControlReadOrCreate,
    ) -> impl Future<Output = Result<Option<PublicSiteControlRow>, Self::Error>> + Send + 'a {
        assert_eq!(sql, PUBLIC_SITE_CONTROL_SELECT_SQL);
        assert_eq!(request, PUBLIC_SITE_CONTROL_READ_OR_CREATE);
        assert!(matches!(scope, KeyedReadScope::Inside(_)));
        ready(Ok(Some(PublicSiteControlRow {
            crawler_policy: StoredCrawlerPolicy {
                ai_crawlers: Some("disallow".into()),
                disallow_paths: Some(vec![Some("/admin".into())]),
            },
            leaderboard_indexing_enabled: false,
            leaderboard_sharing_enabled: true,
            maintenance_enabled: true,
            maintenance_message: "Public maintenance".into(),
        })))
    }

    /// This existing-row fixture never samples a public creation clock.
    fn sample_site_control_create_millis(&mut self) -> i64 {
        panic!("existing public singleton")
    }

    /// This existing-row fixture never inserts the public singleton.
    fn insert_site_control<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        _sql: &'static str,
        _bind: PublicSiteControlCreateBind,
    ) -> impl Future<Output = Result<Option<PublicSiteControlRow>, Self::Error>> + Send + 'a {
        ready(Err("unexpected public insert"))
    }

    /// Commit the inert public singleton transaction.
    fn commit_site_control(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(transaction, 9);
        ready(Ok(()))
    }

    /// Return one published public projection.
    fn select_public_announcements(
        &mut self,
        _sql: &'static str,
        request: PublicAnnouncementRead,
    ) -> impl Future<Output = Result<Vec<PublicAnnouncement>, Self::Error>> + Send {
        assert_eq!(request, PUBLIC_ANNOUNCEMENT_READ);
        ready(Ok(vec![PublicAnnouncement {
            body: "Published body".into(),
            id: "published".into(),
            title: "Published".into(),
        }]))
    }
}

/// Immediate public SQL task owner used by the composed adapter fixture.
struct PublicOwner {
    state: Arc<Mutex<State>>,
}

impl PublicContentSqlTaskOwner for PublicOwner {
    type Transport = Transport;
    type Read<T: Send + 'static> = Receipt<T, PublicContentSqlError<&'static str>>;

    /// Supply independent public transports.
    fn transport(
        &mut self,
        kind: super::super::public_content_sql::PublicContentSqlReadKind,
    ) -> Self::Transport {
        let label = match kind {
            super::super::public_content_sql::PublicContentSqlReadKind::SiteControl => {
                "public-site"
            }
            super::super::public_content_sql::PublicContentSqlReadKind::Announcements => {
                "public-announcements"
            }
        };
        Transport::new(Arc::clone(&self.state), label)
    }

    /// Settle ready SQL fixture operations at issue time.
    fn issue<T: Send + 'static>(
        &mut self,
        operation: impl Future<
            Output = Result<
                T,
                PublicContentSqlError<<Self::Transport as PublicContentSqlTransport>::Error>,
            >,
        > + Send
        + 'static,
    ) -> Self::Read<T> {
        Receipt(Some(run(operation)))
    }
}

/// Combined task owner proving the concrete service adapter composes both owners.
struct Owner {
    state: Arc<Mutex<State>>,
}

impl AdminContentSqlTaskOwner for Owner {
    type Error = &'static str;
    type PublicTransport = Transport;
    type PublicOwner = PublicOwner;
    type AdminTransport = Transport;
    type Read<T: Send + 'static> = Receipt<T, AdminContentSqlError<&'static str>>;

    /// Return one fresh public task owner over shared fixture state.
    fn public_content_owner(&mut self) -> Self::PublicOwner {
        PublicOwner {
            state: Arc::clone(&self.state),
        }
    }

    /// Supply one exact branch transport.
    fn admin_transport(&mut self, kind: AdminContentSqlTransportKind) -> Self::AdminTransport {
        let label = match kind {
            AdminContentSqlTransportKind::AdminAnnouncements => "admin-read",
            AdminContentSqlTransportKind::AnnouncementMutation => "announcement-mutation",
            AdminContentSqlTransportKind::SiteControlMutation => "site-mutation",
        };
        Transport::new(Arc::clone(&self.state), label)
    }

    /// Settle ready fixture operations after ownership transfer.
    fn issue<T: Send + 'static>(
        &mut self,
        operation: impl Future<Output = Result<T, AdminContentSqlError<Self::Error>>> + Send + 'static,
    ) -> Self::Read<T> {
        Receipt(Some(run(operation)))
    }

    /// Return one deterministic version-four UUID.
    fn random_uuid(&mut self) -> String {
        "123e4567-e89b-42d3-a456-426614174000".into()
    }
}

/// Construct a persisted owner announcement.
fn admin_announcement() -> AdminAnnouncement {
    AdminAnnouncement {
        body: "Old body".into(),
        id: "123e4567-e89b-42d3-a456-426614174000".into(),
        published: false,
        title: "Same title".into(),
    }
}

/// Construct the exact default singleton JSON.
fn default_site() -> AdminSiteControlStoredRow {
    AdminSiteControlStoredRow {
        crawler_policy: AdminStoredJsonValue::Object(vec![
            (
                "aiCrawlers".into(),
                AdminStoredJsonValue::String("allow".into()),
            ),
            (
                "disallowPaths".into(),
                AdminStoredJsonValue::Array(Vec::new()),
            ),
        ]),
        leaderboard_indexing_enabled: true,
        leaderboard_sharing_enabled: true,
        maintenance_enabled: false,
        maintenance_message: String::new(),
    }
}

/// Build initialized shared state for adapter tests.
fn state() -> Arc<Mutex<State>> {
    Arc::new(Mutex::new(State {
        announcement_exists: true,
        site_exists: true,
        announcement: Some(admin_announcement()),
        site: Some(default_site()),
        ..State::default()
    }))
}

/// Build one valid service announcement body.
fn announcement_body(body: &str) -> AdminContentObject {
    vec![
        ("body".into(), Json::String(body.into())),
        ("published".into(), Json::Bool(false)),
        ("title".into(), Json::String("Same title".into())),
    ]
}

/// Shared keyed owner preserves find/create timing and exact bind defaults.
#[test]
fn keyed_announcement_create_uses_exact_source_order() {
    let state = state();
    {
        let mut held = state.lock().expect("fixture state");
        held.announcement_exists = false;
        held.announcement = None;
    }
    let mut transport = Transport::new(Arc::clone(&state), "direct");
    let request = AdminAnnouncementFindOrCreate {
        defaults: admin_announcement(),
        id: admin_announcement().id,
    };
    assert_eq!(
        run(load_admin_announcement(&mut transport, request)),
        Ok(admin_announcement())
    );
    let held = state.lock().expect("fixture state");
    assert_eq!(held.clock_reads, 1);
    assert_eq!(
        held.calls,
        [
            "direct:begin:Announcement",
            "direct:announcement:inside",
            "direct:announcement:create",
            "direct:commit:Announcement",
        ]
    );
}

/// Dirty announcement updates match installed field order and skip equal fields.
#[test]
fn announcement_update_writes_only_dirty_fields_and_one_timestamp() {
    let state = state();
    let owner = Owner {
        state: Arc::clone(&state),
    };
    let mut effects = AdminContentSqlEffects::new(owner);
    let output = run(save_admin_announcement(
        "123e4567-e89b-42d3-a456-426614174000",
        announcement_body("New body"),
        &mut effects,
    ))
    .expect("dirty announcement update");
    assert_eq!(output.body, "New body");
    let held = state.lock().expect("fixture state");
    assert_eq!(held.clock_reads, 1);
    let prepared = held.announcement_updates.first().expect("one update");
    assert_eq!(
        prepared.sql,
        r#"UPDATE "Announcements" SET "body"=$1,"updatedAt"=$2 WHERE "id" = $3"#
    );
    assert_eq!(
        prepared.fields,
        [
            AdminContentUpdateField::AnnouncementBody,
            AdminContentUpdateField::UpdatedAt,
        ]
    );
    assert_eq!(
        prepared.binds,
        [
            AdminContentSqlBind::Text("New body".into()),
            AdminContentSqlBind::TimestampMillis(1_775_000_000_000),
            AdminContentSqlBind::Uuid("123e4567-e89b-42d3-a456-426614174000".into()),
        ]
    );
}

/// Equal announcement fields preserve the instance without SQL or clock reads.
#[test]
fn announcement_noop_skips_update_and_timestamp() {
    let state = state();
    let owner = Owner {
        state: Arc::clone(&state),
    };
    let mut effects = AdminContentSqlEffects::new(owner);
    let output = run(save_admin_announcement(
        "123e4567-e89b-42d3-a456-426614174000",
        announcement_body("Old body"),
        &mut effects,
    ))
    .expect("no-op announcement");
    assert_eq!(output, admin_announcement());
    let held = state.lock().expect("fixture state");
    assert_eq!(held.clock_reads, 0);
    assert!(held.announcement_updates.is_empty());
}

/// Full crawler JSON catches extras while unrelated equal fields stay untouched.
#[test]
fn site_settings_compare_full_json_and_write_only_dirty_source_fields() {
    let state = state();
    {
        let mut held = state.lock().expect("fixture state");
        let site = held.site.as_mut().expect("site row");
        site.crawler_policy = AdminStoredJsonValue::Object(vec![
            (
                "disallowPaths".into(),
                AdminStoredJsonValue::Array(Vec::new()),
            ),
            (
                "aiCrawlers".into(),
                AdminStoredJsonValue::String("allow".into()),
            ),
            ("extra".into(), AdminStoredJsonValue::Bool(true)),
        ]);
    }
    let owner = Owner {
        state: Arc::clone(&state),
    };
    let mut effects = AdminContentSqlEffects::new(owner);
    let body = vec![
        (
            "crawlerPolicy".into(),
            Json::Object(vec![
                ("aiCrawlers".into(), Json::String("allow".into())),
                ("disallowPaths".into(), Json::Array(Vec::new())),
            ]),
        ),
        ("leaderboardIndexingEnabled".into(), Json::Bool(true)),
        ("leaderboardSharingEnabled".into(), Json::Bool(true)),
        (
            "maintenance".into(),
            Json::Object(vec![
                ("enabled".into(), Json::Bool(false)),
                ("message".into(), Json::String("Changed".into())),
            ]),
        ),
    ];
    let output = run(save_admin_site_settings(body, &mut effects)).expect("site settings");
    assert_eq!(output.maintenance.message, "Changed");
    let held = state.lock().expect("fixture state");
    assert_eq!(held.clock_reads, 1);
    let prepared = held.site_updates.first().expect("one site update");
    assert_eq!(
        prepared.sql,
        r#"UPDATE "SiteControls" SET "crawlerPolicy"=$1,"maintenanceMessage"=$2,"updatedAt"=$3 WHERE "key" = $4"#
    );
    assert_eq!(
        prepared.fields,
        [
            AdminContentUpdateField::CrawlerPolicy,
            AdminContentUpdateField::MaintenanceMessage,
            AdminContentUpdateField::UpdatedAt,
        ]
    );
    assert!(!prepared.sql.contains("leaderboardIndexingEnabled"));
    assert!(!prepared.sql.contains("leaderboardSharingEnabled"));
    assert!(!prepared.sql.contains("maintenanceEnabled"));
}

/// Key-order-only JSON differences remain equal and produce a true no-op.
#[test]
fn equivalent_crawler_json_key_order_skips_sql() {
    let state = state();
    {
        let mut held = state.lock().expect("fixture state");
        held.site.as_mut().expect("site row").crawler_policy = AdminStoredJsonValue::Object(vec![
            (
                "disallowPaths".into(),
                AdminStoredJsonValue::Array(Vec::new()),
            ),
            (
                "aiCrawlers".into(),
                AdminStoredJsonValue::String("allow".into()),
            ),
        ]);
    }
    let owner = Owner {
        state: Arc::clone(&state),
    };
    let mut effects = AdminContentSqlEffects::new(owner);
    let handle = run(effects.find_or_create_site_control(PUBLIC_SITE_CONTROL_READ_OR_CREATE))
        .expect("site handle");
    let output = run(effects.update_site_control(
        handle,
        AdminSiteControlUpdate::CrawlerPolicy(CrawlerPolicy {
            ai_crawlers: CrawlerAccess::Allow,
            disallow_paths: Vec::new(),
        }),
    ))
    .expect("crawler no-op");
    assert_eq!(output.crawler_policy.ai_crawlers, Some("allow".into()));
    let held = state.lock().expect("fixture state");
    assert_eq!(held.clock_reads, 0);
    assert!(held.site_updates.is_empty());
}

/// Concrete adapter reuses the actual public SQL owner and unfiltered admin read.
#[test]
fn composed_adapter_reads_public_content_and_owner_announcements() {
    let state = state();
    let owner = Owner {
        state: Arc::clone(&state),
    };
    let mut effects = AdminContentSqlEffects::new(owner);
    let output = run(get_admin_content(&mut effects)).expect("composed admin read");
    assert_eq!(output.announcements, [admin_announcement()]);
    assert_eq!(output.crawler_policy.ai_crawlers, CrawlerAccess::Disallow);
    assert_eq!(output.crawler_policy.disallow_paths, ["/admin"]);
    assert_eq!(output.maintenance.message, "Public maintenance");
    assert!(
        state
            .lock()
            .expect("fixture state")
            .calls
            .contains(&"admin-read:admin-read".into())
    );
}

/// Create path proves UUID generation precedes exact announcement defaults.
#[test]
fn composed_create_uses_owner_uuid_and_prepared_find_or_create() {
    let state = state();
    {
        let mut held = state.lock().expect("fixture state");
        held.announcement_exists = false;
        held.announcement = None;
    }
    let owner = Owner {
        state: Arc::clone(&state),
    };
    let mut effects = AdminContentSqlEffects::new(owner);
    let output = run(create_admin_announcement(
        announcement_body("Created body"),
        &mut effects,
    ))
    .expect("created announcement");
    assert_eq!(output.id, "123e4567-e89b-42d3-a456-426614174000");
    assert_eq!(output.body, "Created body");
    assert_eq!(state.lock().expect("fixture state").clock_reads, 1);
}

/// Detached read shapes fail before an owner transport is acquired.
#[test]
fn noncanonical_reads_fail_closed() {
    let state = state();
    let owner = Owner {
        state: Arc::clone(&state),
    };
    let mut effects = AdminContentSqlEffects::new(owner);
    let invalid = AdminAnnouncementRead { order: &[] };
    assert_eq!(
        run(effects.start_admin_announcements(invalid).settle()),
        Err(AdminContentSqlError::NoncanonicalRequest)
    );
    assert!(state.lock().expect("fixture state").calls.is_empty());
}
