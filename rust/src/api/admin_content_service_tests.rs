//! Direct owner content service tests with inert persistence handles.

#![forbid(unsafe_code)]

#[path = "../http/cache.rs"]
pub mod cache;
#[path = "../discovery/mod.rs"]
pub mod discovery;
#[path = "../http/js_safe_integer.rs"]
pub mod js_safe_integer;

pub mod http {
    pub mod admin_typed_confirmation {
        #[derive(Clone, Debug, PartialEq)]
        pub enum AdminConfirmationJsonValue {
            Null,
            Bool(bool),
            Number(f64),
            String(String),
            Array(Vec<AdminConfirmationJsonValue>),
            Object(Vec<(String, AdminConfirmationJsonValue)>),
        }
    }

    pub use crate::cache;
    pub use crate::js_safe_integer;
}

pub mod admin_content_policy {
    use crate::http::admin_typed_confirmation::AdminConfirmationJsonValue;

    pub type AdminContentObject = Vec<(String, AdminConfirmationJsonValue)>;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum CrawlerAccess {
        Allow,
        Disallow,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    pub struct CrawlerPolicy {
        pub ai_crawlers: CrawlerAccess,
        pub disallow_paths: Vec<String>,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    pub struct AdminAnnouncement {
        pub body: String,
        pub id: String,
        pub published: bool,
        pub title: String,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    pub struct MaintenanceBanner {
        pub enabled: bool,
        pub message: String,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    pub struct SiteSettings {
        pub crawler_policy: CrawlerPolicy,
        pub leaderboard_indexing_enabled: bool,
        pub leaderboard_sharing_enabled: bool,
        pub maintenance: MaintenanceBanner,
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct LeaderboardDiscovery {
        pub indexing_enabled: bool,
        pub sharing_enabled: bool,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    pub struct AdminContent {
        pub announcements: Vec<AdminAnnouncement>,
        pub crawler_policy: CrawlerPolicy,
        pub leaderboard_indexing_enabled: bool,
        pub leaderboard_sharing_enabled: bool,
        pub maintenance: MaintenanceBanner,
    }
}

#[path = "admin_content_service.rs"]
pub mod admin_content_service;
#[path = "public_content_read.rs"]
pub mod public_content_read;

use admin_content_policy::{
    AdminAnnouncement, AdminContentObject, CrawlerAccess, CrawlerPolicy, LeaderboardDiscovery,
    MaintenanceBanner, SiteSettings,
};
use admin_content_service::{
    ADMIN_ANNOUNCEMENT_READ, AdminAnnouncementFindOrCreate, AdminAnnouncementRead,
    AdminAnnouncementUpdate, AdminContentServiceEffects, AdminContentServiceError,
    AdminSiteControlRow, AdminSiteControlUpdate, create_admin_announcement, get_admin_content,
    save_admin_announcement, save_admin_site_settings, set_admin_crawler_policy,
    set_admin_leaderboard_discovery, set_admin_maintenance,
};
use http::admin_typed_confirmation::AdminConfirmationJsonValue as Json;
use public_content_read::{
    PublicContent, PublicCrawlerAccess, PublicCrawlerPolicy, PublicMaintenance,
    PublicSiteControlReadOrCreate, StartedPublicContentRead, StoredCrawlerPolicy,
};
use std::{
    future::{Future, ready},
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

type FixtureResult<T> = Result<T, &'static str>;

/// One fixture outcome that either settles immediately or remains detached.
enum FixtureOutcome<T> {
    Ready(FixtureResult<T>),
    Pending,
}

/// One already-started operation with shared custody evidence.
struct FixtureRead<T> {
    branch: &'static str,
    live: Arc<Mutex<bool>>,
    outcome: FixtureOutcome<T>,
    trace: Arc<Mutex<Vec<String>>>,
}

/// One observer whose drop leaves its started operation live.
struct FixtureSettlement<T> {
    branch: &'static str,
    completed: bool,
    live: Arc<Mutex<bool>>,
    outcome: FixtureOutcome<T>,
    trace: Arc<Mutex<Vec<String>>>,
}

impl<T: Unpin> Future for FixtureSettlement<T> {
    type Output = FixtureResult<T>;

    /// Poll one controlled outcome without taking started-operation custody.
    fn poll(mut self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        self.trace
            .lock()
            .expect("fixture trace poisoned")
            .push(format!("{}:poll", self.branch));
        // retain custody while this observer is pending
        if matches!(self.outcome, FixtureOutcome::Pending) {
            return Poll::Pending;
        }
        self.completed = true;
        *self.live.lock().expect("fixture lifecycle poisoned") = false;
        match std::mem::replace(&mut self.outcome, FixtureOutcome::Pending) {
            FixtureOutcome::Ready(result) => Poll::Ready(result),
            FixtureOutcome::Pending => unreachable!("pending handled above"),
        }
    }
}

impl<T> Drop for FixtureSettlement<T> {
    /// Record only a fail-fast observer drop.
    fn drop(&mut self) {
        // distinguish detached failure cleanup from ready cleanup
        if !self.completed {
            self.trace
                .lock()
                .expect("fixture trace poisoned")
                .push(format!("{}:observer-dropped", self.branch));
        }
    }
}

impl<T: Send + Unpin> StartedPublicContentRead for FixtureRead<T> {
    type Output = T;
    type Error = &'static str;

    /// Attach a completion observer while retaining independent custody.
    fn settle(self) -> impl Future<Output = FixtureResult<T>> + Send {
        self.trace
            .lock()
            .expect("fixture trace poisoned")
            .push(format!("{}:settle", self.branch));
        FixtureSettlement {
            branch: self.branch,
            completed: false,
            live: self.live,
            outcome: self.outcome,
            trace: self.trace,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Call {
    Uuid,
    FindAnnouncement(AdminAnnouncementFindOrCreate),
    UpdateAnnouncement(String, AdminAnnouncementUpdate),
    FindSite(PublicSiteControlReadOrCreate),
    UpdateSite(AdminSiteControlUpdate),
}

/// Inert service effects with explicit instance handles and returned rows.
struct FixtureEffects {
    public: Option<FixtureOutcome<PublicContent>>,
    public_live: Arc<Mutex<bool>>,
    announcements: Option<FixtureOutcome<Vec<AdminAnnouncement>>>,
    announcements_live: Arc<Mutex<bool>>,
    trace: Arc<Mutex<Vec<String>>>,
    calls: Vec<Call>,
    announcement_result: FixtureResult<AdminAnnouncement>,
    site_result: FixtureResult<AdminSiteControlRow>,
    fail_find: Option<&'static str>,
}

impl FixtureEffects {
    /// Build one ready fixture with deliberately non-default returned fields.
    fn ready() -> Self {
        Self::with_reads(
            FixtureOutcome::Ready(Ok(public_content())),
            FixtureOutcome::Ready(Ok(admin_announcements())),
        )
    }

    /// Bind controlled read outcomes to fresh detached lifecycles.
    fn with_reads(
        public: FixtureOutcome<PublicContent>,
        announcements: FixtureOutcome<Vec<AdminAnnouncement>>,
    ) -> Self {
        Self {
            public: Some(public),
            public_live: Arc::new(Mutex::new(false)),
            announcements: Some(announcements),
            announcements_live: Arc::new(Mutex::new(false)),
            trace: Arc::new(Mutex::new(Vec::new())),
            calls: Vec::new(),
            announcement_result: Ok(AdminAnnouncement {
                body: "stored body".into(),
                id: "stored-id".into(),
                published: false,
                title: "stored title".into(),
            }),
            site_result: Ok(site_row()),
            fail_find: None,
        }
    }

    /// Return exact lifecycle observations in order.
    fn trace(&self) -> Vec<String> {
        self.trace.lock().expect("fixture trace poisoned").clone()
    }
}

impl AdminContentServiceEffects for FixtureEffects {
    type Error = &'static str;
    type PublicContentRead = FixtureRead<PublicContent>;
    type AdminAnnouncementRead = FixtureRead<Vec<AdminAnnouncement>>;
    type AnnouncementHandle = String;
    type SiteControlHandle = ();

    /// Start the public-content operation before the owner announcement query.
    fn start_public_content_read(&mut self) -> Self::PublicContentRead {
        *self.public_live.lock().expect("fixture lifecycle poisoned") = true;
        self.trace
            .lock()
            .expect("fixture trace poisoned")
            .push("public:start".into());
        FixtureRead {
            branch: "public",
            live: Arc::clone(&self.public_live),
            outcome: self.public.take().expect("single public start"),
            trace: Arc::clone(&self.trace),
        }
    }

    /// Verify the exact unfiltered owner ordering request.
    fn start_admin_announcements(
        &mut self,
        request: AdminAnnouncementRead,
    ) -> Self::AdminAnnouncementRead {
        assert_eq!(request, ADMIN_ANNOUNCEMENT_READ);
        *self
            .announcements_live
            .lock()
            .expect("fixture lifecycle poisoned") = true;
        self.trace
            .lock()
            .expect("fixture trace poisoned")
            .push("announcements:start".into());
        FixtureRead {
            branch: "announcements",
            live: Arc::clone(&self.announcements_live),
            outcome: self
                .announcements
                .take()
                .expect("single announcement start"),
            trace: Arc::clone(&self.trace),
        }
    }

    /// Record identifier generation independently from validation.
    fn random_uuid(&mut self) -> String {
        self.calls.push(Call::Uuid);
        "123e4567-e89b-42d3-a456-426614174000".into()
    }

    /// Retain the exact defaults and return one primary-key instance handle.
    fn find_or_create_announcement(
        &mut self,
        request: AdminAnnouncementFindOrCreate,
    ) -> impl Future<Output = FixtureResult<Self::AnnouncementHandle>> + Send {
        let id = request.id.clone();
        self.calls.push(Call::FindAnnouncement(request));
        ready(self.fail_find.map_or(Ok(id), Err))
    }

    /// Record the instance update and return actual stored fields.
    fn update_announcement(
        &mut self,
        handle: Self::AnnouncementHandle,
        update: AdminAnnouncementUpdate,
    ) -> impl Future<Output = FixtureResult<AdminAnnouncement>> + Send {
        self.calls.push(Call::UpdateAnnouncement(handle, update));
        ready(self.announcement_result.clone())
    }

    /// Verify the exact singleton key and defaults.
    fn find_or_create_site_control(
        &mut self,
        request: PublicSiteControlReadOrCreate,
    ) -> impl Future<Output = FixtureResult<Self::SiteControlHandle>> + Send {
        self.calls.push(Call::FindSite(request));
        ready(self.fail_find.map_or(Ok(()), Err))
    }

    /// Record one focused update and return the actual singleton projection.
    fn update_site_control(
        &mut self,
        _handle: Self::SiteControlHandle,
        update: AdminSiteControlUpdate,
    ) -> impl Future<Output = FixtureResult<AdminSiteControlRow>> + Send {
        self.calls.push(Call::UpdateSite(update));
        ready(self.site_result.clone())
    }
}

/// Poll only fixture futures expected to settle in the first turn.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture service unexpectedly pending"),
    }
}

/// Build current normalized public content with no owner-only fields.
fn public_content() -> PublicContent {
    PublicContent {
        announcements: Vec::new(),
        crawler_policy: PublicCrawlerPolicy {
            ai_crawlers: PublicCrawlerAccess::Disallow,
            disallow_paths: vec!["/account", "/logout"],
        },
        leaderboard_indexing_enabled: false,
        leaderboard_sharing_enabled: true,
        maintenance: PublicMaintenance {
            enabled: true,
            message: "Public message".into(),
        },
    }
}

/// Build owner-visible announcements in source database order.
fn admin_announcements() -> Vec<AdminAnnouncement> {
    vec![
        AdminAnnouncement {
            body: "Newest body".into(),
            id: "b".into(),
            published: false,
            title: "Newest".into(),
        },
        AdminAnnouncement {
            body: "Tie body".into(),
            id: "a".into(),
            published: true,
            title: "Tie".into(),
        },
    ]
}

/// Build actual singleton return values distinct from requested updates.
fn site_row() -> AdminSiteControlRow {
    AdminSiteControlRow {
        crawler_policy: StoredCrawlerPolicy {
            ai_crawlers: Some("allow".into()),
            disallow_paths: Some(vec![Some("/logout".into()), Some("/account".into())]),
        },
        leaderboard_indexing_enabled: false,
        leaderboard_sharing_enabled: true,
        maintenance_enabled: false,
        maintenance_message: "stored maintenance".into(),
    }
}

/// Build a valid announcement body.
fn announcement_body(title: String, body: String, published: bool) -> AdminContentObject {
    vec![
        ("title".into(), Json::String(title)),
        ("body".into(), Json::String(body)),
        ("published".into(), Json::Bool(published)),
    ]
}

/// Build a valid crawler policy body with optional extra middleware fields.
fn crawler_body(paths: Vec<Json>) -> AdminContentObject {
    vec![
        (
            "action".into(),
            Json::String("update-crawler-policy".into()),
        ),
        ("aiCrawlers".into(), Json::String("disallow".into())),
        ("disallowPaths".into(), Json::Array(paths)),
        ("target".into(), Json::String("site:crawler-policy".into())),
    ]
}

/// Preserve the public projection, owner publication state, and read start order.
#[test]
fn reads_public_content_and_all_announcements_concurrently() {
    let mut effects = FixtureEffects::ready();
    let content = settle(get_admin_content(&mut effects)).expect("admin read succeeds");
    assert_eq!(content.announcements, admin_announcements());
    assert_eq!(content.crawler_policy.ai_crawlers, CrawlerAccess::Disallow);
    assert_eq!(
        content.crawler_policy.disallow_paths,
        ["/account", "/logout"]
    );
    assert!(!content.leaderboard_indexing_enabled);
    assert!(content.leaderboard_sharing_enabled);
    assert_eq!(content.maintenance.message, "Public message");
    assert_eq!(
        effects.trace(),
        [
            "public:start",
            "announcements:start",
            "public:settle",
            "announcements:settle",
            "public:poll",
            "announcements:poll",
        ]
    );
    assert_eq!(
        ADMIN_ANNOUNCEMENT_READ
            .order
            .iter()
            .map(|order| (order.column.as_str(), order.direction.as_str()))
            .collect::<Vec<_>>(),
        [("updatedAt", "DESC"), ("id", "ASC")]
    );
}

/// A failed owner query drops only its observer, not the started public operation.
#[test]
fn read_failure_retains_detached_sibling_custody() {
    let mut effects = FixtureEffects::with_reads(
        FixtureOutcome::Pending,
        FixtureOutcome::Ready(Err("admin announcement read")),
    );
    assert_eq!(
        settle(get_admin_content(&mut effects)),
        Err("admin announcement read")
    );
    assert!(
        *effects
            .public_live
            .lock()
            .expect("fixture lifecycle poisoned")
    );
    assert_eq!(
        effects.trace(),
        [
            "public:start",
            "announcements:start",
            "public:settle",
            "announcements:settle",
            "public:poll",
            "announcements:poll",
            "public:observer-dropped",
        ]
    );
}

/// UUID generation precedes validation and valid writes use find-or-create then update.
#[test]
fn create_and_save_announcement_preserve_order_trim_and_actual_row() {
    let mut invalid = FixtureEffects::ready();
    assert_eq!(
        settle(create_admin_announcement(
            announcement_body(" \u{feff} ".into(), "body".into(), false),
            &mut invalid,
        )),
        Err(AdminContentServiceError::Validation("Invalid announcement"))
    );
    assert_eq!(invalid.calls, [Call::Uuid]);

    let mut effects = FixtureEffects::ready();
    let output = settle(create_admin_announcement(
        announcement_body(
            " \u{feff}Notice\u{00a0} ".into(),
            " \nBody\u{2029} ".into(),
            true,
        ),
        &mut effects,
    ))
    .expect("valid announcement");
    assert_eq!(output.title, "stored title");
    assert_eq!(output.id, "stored-id");
    assert_eq!(effects.calls[0], Call::Uuid);
    let Call::FindAnnouncement(find) = &effects.calls[1] else {
        panic!("expected find call");
    };
    assert_eq!(find.id, "123e4567-e89b-42d3-a456-426614174000");
    assert_eq!(find.defaults.title, "Notice");
    assert_eq!(find.defaults.body, "Body");
    assert!(find.defaults.published);
    assert_eq!(
        effects.calls[2],
        Call::UpdateAnnouncement(
            "123e4567-e89b-42d3-a456-426614174000".into(),
            AdminAnnouncementUpdate {
                body: "Body".into(),
                published: true,
                title: "Notice".into(),
            }
        )
    );

    let mut overlong = FixtureEffects::ready();
    assert_eq!(
        settle(save_admin_announcement(
            "id",
            announcement_body("😀".repeat(91), String::new(), false),
            &mut overlong,
        )),
        Err(AdminContentServiceError::Validation("Invalid announcement"))
    );
    assert!(overlong.calls.is_empty());
}

/// Maintenance validates raw UTF-16 length, then returns actual updated row fields.
#[test]
fn maintenance_preserves_pretrim_guard_and_instance_update() {
    let mut invalid = FixtureEffects::ready();
    let raw = format!(" {} ", "x".repeat(499));
    assert_eq!(
        settle(set_admin_maintenance(
            vec![
                ("enabled".into(), Json::Bool(true)),
                ("message".into(), Json::String(raw)),
            ],
            &mut invalid,
        )),
        Err(AdminContentServiceError::Validation(
            "Invalid maintenance banner"
        ))
    );
    assert!(invalid.calls.is_empty());

    let mut effects = FixtureEffects::ready();
    let output = settle(set_admin_maintenance(
        vec![
            ("enabled".into(), Json::Bool(true)),
            (
                "message".into(),
                Json::String(" \u{feff}Brief\u{00a0} ".into()),
            ),
        ],
        &mut effects,
    ))
    .expect("valid maintenance");
    assert_eq!(
        output,
        MaintenanceBanner {
            enabled: false,
            message: "stored maintenance".into(),
        }
    );
    assert!(matches!(effects.calls[0], Call::FindSite(_)));
    assert_eq!(
        effects.calls[1],
        Call::UpdateSite(AdminSiteControlUpdate::Maintenance(MaintenanceBanner {
            enabled: true,
            message: "Brief".into(),
        }))
    );
}

/// Crawler mutation reuses the generated allowlist, order, and deduplication.
#[test]
fn crawler_policy_is_strict_and_returns_the_normalized_input() {
    let mut effects = FixtureEffects::ready();
    let output = settle(set_admin_crawler_policy(
        crawler_body(vec![
            Json::String("/logout".into()),
            Json::String("/account".into()),
            Json::String("/logout".into()),
        ]),
        &mut effects,
    ))
    .expect("valid crawler policy");
    assert_eq!(
        output,
        CrawlerPolicy {
            ai_crawlers: CrawlerAccess::Disallow,
            disallow_paths: vec!["/account".into(), "/logout".into()],
        }
    );
    assert_eq!(
        effects.calls[1],
        Call::UpdateSite(AdminSiteControlUpdate::CrawlerPolicy(output))
    );

    let mut invalid = FixtureEffects::ready();
    assert_eq!(
        settle(set_admin_crawler_policy(
            crawler_body(vec![Json::String("/private".into())]),
            &mut invalid,
        )),
        Err(AdminContentServiceError::Validation(
            "Invalid crawler policy"
        ))
    );
    assert!(invalid.calls.is_empty());
}

/// Discovery mutation returns actual instance values rather than requested booleans.
#[test]
fn leaderboard_discovery_returns_updated_row_fields() {
    let mut effects = FixtureEffects::ready();
    let output = settle(set_admin_leaderboard_discovery(
        vec![
            ("indexingEnabled".into(), Json::Bool(true)),
            ("sharingEnabled".into(), Json::Bool(false)),
        ],
        &mut effects,
    ))
    .expect("valid leaderboard discovery");
    assert_eq!(
        output,
        LeaderboardDiscovery {
            indexing_enabled: false,
            sharing_enabled: true,
        }
    );
    assert_eq!(
        effects.calls[1],
        Call::UpdateSite(AdminSiteControlUpdate::LeaderboardDiscovery(
            LeaderboardDiscovery {
                indexing_enabled: true,
                sharing_enabled: false,
            }
        ))
    );
}

/// Combined settings validate atomically and normalize actual returned crawler JSON.
#[test]
fn site_settings_update_all_fields_and_project_the_actual_row() {
    let body = vec![
        (
            "crawlerPolicy".into(),
            Json::Object(crawler_body(vec![
                Json::String("/logout".into()),
                Json::String("/account".into()),
            ])),
        ),
        ("leaderboardIndexingEnabled".into(), Json::Bool(true)),
        ("leaderboardSharingEnabled".into(), Json::Bool(false)),
        (
            "maintenance".into(),
            Json::Object(vec![
                ("enabled".into(), Json::Bool(true)),
                ("message".into(), Json::String(" Site notice ".into())),
            ]),
        ),
    ];
    let mut effects = FixtureEffects::ready();
    let output =
        settle(save_admin_site_settings(body, &mut effects)).expect("valid combined settings");
    assert_eq!(
        output,
        SiteSettings {
            crawler_policy: CrawlerPolicy {
                ai_crawlers: CrawlerAccess::Allow,
                disallow_paths: vec!["/account".into(), "/logout".into()],
            },
            leaderboard_indexing_enabled: false,
            leaderboard_sharing_enabled: true,
            maintenance: MaintenanceBanner {
                enabled: false,
                message: "stored maintenance".into(),
            },
        }
    );
    let Call::UpdateSite(AdminSiteControlUpdate::SiteSettings(requested)) = &effects.calls[1]
    else {
        panic!("expected combined update");
    };
    assert_eq!(
        requested.crawler_policy.ai_crawlers,
        CrawlerAccess::Disallow
    );
    assert_eq!(requested.maintenance.message, "Site notice");
    assert!(requested.leaderboard_indexing_enabled);
    assert!(!requested.leaderboard_sharing_enabled);
}

/// Adapter failures remain opaque and stop the second write in each sequence.
#[test]
fn persistence_failure_is_not_reclassified_as_validation() {
    let mut effects = FixtureEffects::ready();
    effects.fail_find = Some("find failed");
    let error = settle(save_admin_announcement(
        "id",
        announcement_body("Notice".into(), "Body".into(), false),
        &mut effects,
    ));
    assert_eq!(error, Err(AdminContentServiceError::Effect("find failed")));
    assert_eq!(error.unwrap_err().validation_message(), None);
    assert_eq!(effects.calls.len(), 1);
}
