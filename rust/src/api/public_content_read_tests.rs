//! Direct public-content orchestration tests with inert started-read effects.

#![forbid(unsafe_code)]

#[path = "../http/cache.rs"]
pub mod cache;
pub mod http {
    pub use crate::cache;
}
#[path = "../discovery/mod.rs"]
pub mod discovery;
#[path = "public_content_read.rs"]
pub mod public_content_read;

use public_content_read::{
    PUBLIC_ANNOUNCEMENT_READ, PUBLIC_SITE_CONTROL_READ_OR_CREATE, PublicAnnouncement,
    PublicAnnouncementColumn, PublicAnnouncementOrderColumn, PublicAnnouncementOrderDirection,
    PublicAnnouncementRead, PublicContentReadEffects, PublicCrawlerAccess,
    PublicSiteControlReadOrCreate, PublicSiteControlRow, StartedPublicContentRead,
    StoredCrawlerPolicy, read_public_content,
};
use std::{
    future::Future,
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

type FixtureResult<T> = Result<T, &'static str>;

/// One fixture result that is either immediately observable or remains detached.
enum FixtureOutcome<T> {
    Ready(FixtureResult<T>),
    Pending,
}

/// One already-started operation with shared lifecycle evidence.
struct FixtureRead<T> {
    branch: &'static str,
    live: Arc<Mutex<bool>>,
    outcome: FixtureOutcome<T>,
    trace: Arc<Mutex<Vec<String>>>,
}

/// One completion observer whose drop cannot cancel its started operation.
struct FixtureSettlement<T> {
    branch: &'static str,
    completed: bool,
    live: Arc<Mutex<bool>>,
    outcome: FixtureOutcome<T>,
    trace: Arc<Mutex<Vec<String>>>,
}

impl<T: Unpin> Future for FixtureSettlement<T> {
    type Output = FixtureResult<T>;

    /// Poll the controlled result without granting cancellation custody.
    fn poll(mut self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        self.trace
            .lock()
            .expect("fixture trace poisoned")
            .push(format!("{}:poll", self.branch));
        // retain the started operation when the observer has no result yet
        if matches!(self.outcome, FixtureOutcome::Pending) {
            return Poll::Pending;
        }
        self.completed = true;
        *self.live.lock().expect("fixture lifecycle poisoned") = false;
        match std::mem::replace(&mut self.outcome, FixtureOutcome::Pending) {
            FixtureOutcome::Ready(result) => Poll::Ready(result),
            FixtureOutcome::Pending => unreachable!("pending outcome returned above"),
        }
    }
}

impl<T> Drop for FixtureSettlement<T> {
    /// Record a detached observer drop while leaving operation custody live.
    fn drop(&mut self) {
        // distinguish a fail-fast observer drop from ordinary ready cleanup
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

    /// Attach a completion observer without changing started-operation ownership.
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

/// Supply one independent result for each source read.
struct FixtureEffects {
    announcements: Option<FixtureOutcome<Vec<PublicAnnouncement>>>,
    announcements_live: Arc<Mutex<bool>>,
    site_control: Option<FixtureOutcome<PublicSiteControlRow>>,
    site_control_live: Arc<Mutex<bool>>,
    trace: Arc<Mutex<Vec<String>>>,
}

impl FixtureEffects {
    /// Bind controlled site and announcement outcomes to fresh detached lifecycles.
    fn new(
        site_control: FixtureOutcome<PublicSiteControlRow>,
        announcements: FixtureOutcome<Vec<PublicAnnouncement>>,
    ) -> Self {
        Self {
            announcements: Some(announcements),
            announcements_live: Arc::new(Mutex::new(false)),
            site_control: Some(site_control),
            site_control_live: Arc::new(Mutex::new(false)),
            trace: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Return exact lifecycle observations in their source order.
    fn trace(&self) -> Vec<String> {
        self.trace.lock().expect("fixture trace poisoned").clone()
    }
}

impl PublicContentReadEffects for FixtureEffects {
    type Error = &'static str;
    type SiteControlRead = FixtureRead<PublicSiteControlRow>;
    type AnnouncementRead = FixtureRead<Vec<PublicAnnouncement>>;

    /// Start the exact singleton request before either observer is attached.
    fn start_site_control_read_or_create(
        &mut self,
        request: PublicSiteControlReadOrCreate,
    ) -> Self::SiteControlRead {
        assert_eq!(request, PUBLIC_SITE_CONTROL_READ_OR_CREATE);
        *self
            .site_control_live
            .lock()
            .expect("fixture lifecycle poisoned") = true;
        self.trace
            .lock()
            .expect("fixture trace poisoned")
            .push("site:start".into());
        FixtureRead {
            branch: "site",
            live: Arc::clone(&self.site_control_live),
            outcome: self.site_control.take().expect("single site start"),
            trace: Arc::clone(&self.trace),
        }
    }

    /// Start the exact published announcement request before settlement begins.
    fn start_published_announcements(
        &mut self,
        request: PublicAnnouncementRead,
    ) -> Self::AnnouncementRead {
        assert_eq!(request, PUBLIC_ANNOUNCEMENT_READ);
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
}

/// Poll only a fixture service invocation that must settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture service unexpectedly remained pending"),
    }
}

/// Build one successful stored singleton projection.
fn site_control(policy: StoredCrawlerPolicy) -> PublicSiteControlRow {
    PublicSiteControlRow {
        crawler_policy: policy,
        leaderboard_indexing_enabled: false,
        leaderboard_sharing_enabled: true,
        maintenance_enabled: true,
        maintenance_message: "Use the Anacortes alternate".into(),
    }
}

/// Lock the singleton defaults and published query shape to the TypeScript source.
#[test]
fn public_content_preserves_exact_persistence_requests() {
    assert_eq!(PUBLIC_SITE_CONTROL_READ_OR_CREATE.key, "public");
    assert_eq!(
        PUBLIC_SITE_CONTROL_READ_OR_CREATE
            .defaults
            .crawler_ai_crawlers,
        "allow"
    );
    assert!(
        PUBLIC_SITE_CONTROL_READ_OR_CREATE
            .defaults
            .crawler_disallow_paths
            .is_empty()
    );
    const {
        assert!(
            PUBLIC_SITE_CONTROL_READ_OR_CREATE
                .defaults
                .leaderboard_indexing_enabled
        );
        assert!(
            PUBLIC_SITE_CONTROL_READ_OR_CREATE
                .defaults
                .leaderboard_sharing_enabled
        );
        assert!(
            !PUBLIC_SITE_CONTROL_READ_OR_CREATE
                .defaults
                .maintenance_enabled
        );
    }
    assert_eq!(
        PUBLIC_SITE_CONTROL_READ_OR_CREATE
            .defaults
            .maintenance_message,
        ""
    );
    const {
        assert!(PUBLIC_ANNOUNCEMENT_READ.published);
    }
    assert_eq!(
        PUBLIC_ANNOUNCEMENT_READ
            .attributes
            .iter()
            .map(|column| column.as_str())
            .collect::<Vec<_>>(),
        ["id", "title", "body"]
    );
    assert_eq!(
        PUBLIC_ANNOUNCEMENT_READ
            .order
            .iter()
            .map(|order| (order.column.as_str(), order.direction.as_str()))
            .collect::<Vec<_>>(),
        [("updatedAt", "DESC"), ("id", "ASC")]
    );
    assert_eq!(
        PUBLIC_ANNOUNCEMENT_READ.attributes,
        [
            PublicAnnouncementColumn::Id,
            PublicAnnouncementColumn::Title,
            PublicAnnouncementColumn::Body,
        ]
    );
    assert_eq!(
        PUBLIC_ANNOUNCEMENT_READ.order[0].column,
        PublicAnnouncementOrderColumn::UpdatedAt
    );
    assert_eq!(
        PUBLIC_ANNOUNCEMENT_READ.order[0].direction,
        PublicAnnouncementOrderDirection::Descending
    );
}

/// Preserve public fields, source announcement order, and shared path normalization.
#[test]
fn public_content_projects_valid_content_after_both_started_reads() {
    let announcements = vec![
        PublicAnnouncement {
            body: "new body".into(),
            id: "b".into(),
            title: "new".into(),
        },
        PublicAnnouncement {
            body: "tie body".into(),
            id: "a".into(),
            title: "tie".into(),
        },
    ];
    let mut effects = FixtureEffects::new(
        FixtureOutcome::Ready(Ok(site_control(StoredCrawlerPolicy {
            ai_crawlers: Some("disallow".into()),
            disallow_paths: Some(vec![
                Some("/logout".into()),
                Some("/account".into()),
                Some("/logout".into()),
            ]),
        }))),
        FixtureOutcome::Ready(Ok(announcements.clone())),
    );
    let content = settle(read_public_content(&mut effects)).expect("public content succeeds");
    assert_eq!(content.announcements, announcements);
    assert_eq!(
        content.crawler_policy.ai_crawlers,
        PublicCrawlerAccess::Disallow
    );
    assert_eq!(
        content.crawler_policy.disallow_paths,
        ["/account", "/logout"]
    );
    assert!(!content.leaderboard_indexing_enabled);
    assert!(content.leaderboard_sharing_enabled);
    assert!(content.maintenance.enabled);
    assert_eq!(content.maintenance.message, "Use the Anacortes alternate");
    assert_eq!(
        effects.trace(),
        [
            "site:start",
            "announcements:start",
            "site:settle",
            "announcements:settle",
            "site:poll",
            "announcements:poll",
        ]
    );
}

/// Default only malformed successful crawler JSON, never a failed source read.
#[test]
fn public_content_defaults_only_invalid_successful_crawler_policy() {
    let mut effects = FixtureEffects::new(
        FixtureOutcome::Ready(Ok(site_control(StoredCrawlerPolicy {
            ai_crawlers: Some("disallow".into()),
            disallow_paths: Some(vec![Some("/admin".into()), None]),
        }))),
        FixtureOutcome::Ready(Ok(Vec::new())),
    );
    let content = settle(read_public_content(&mut effects)).expect("row read succeeds");
    assert_eq!(
        content.crawler_policy.ai_crawlers,
        PublicCrawlerAccess::Allow
    );
    assert!(content.crawler_policy.disallow_paths.is_empty());

    let mut failed = FixtureEffects::new(
        FixtureOutcome::Ready(Err("site read failed")),
        FixtureOutcome::Pending,
    );
    assert_eq!(
        settle(read_public_content(&mut failed)),
        Err("site read failed")
    );
    assert!(
        *failed
            .announcements_live
            .lock()
            .expect("fixture lifecycle poisoned")
    );
    assert_eq!(
        failed.trace(),
        [
            "site:start",
            "announcements:start",
            "site:settle",
            "announcements:settle",
            "site:poll",
            "announcements:observer-dropped",
        ]
    );
}

/// Fail on the second branch while the first started operation remains detached.
#[test]
fn public_content_observes_second_failure_without_cancelling_started_sibling() {
    let mut effects = FixtureEffects::new(
        FixtureOutcome::Pending,
        FixtureOutcome::Ready(Err("announcement read failed")),
    );
    assert_eq!(
        settle(read_public_content(&mut effects)),
        Err("announcement read failed")
    );
    assert!(
        *effects
            .site_control_live
            .lock()
            .expect("fixture lifecycle poisoned")
    );
    assert_eq!(
        effects.trace(),
        [
            "site:start",
            "announcements:start",
            "site:settle",
            "announcements:settle",
            "site:poll",
            "announcements:poll",
            "site:observer-dropped",
        ]
    );
}
