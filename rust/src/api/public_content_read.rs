//! Held public-content read orchestration without an application or database adapter.

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::{future::Future, task::Poll};

use crate::discovery::robots::{CrawlerAccess, PolicyFields, normalize_crawler_policy};

/// Exact defaults supplied to the public singleton find-or-create boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicSiteControlDefaults {
    pub crawler_ai_crawlers: &'static str,
    pub crawler_disallow_paths: &'static [&'static str],
    pub leaderboard_indexing_enabled: bool,
    pub leaderboard_sharing_enabled: bool,
    pub maintenance_enabled: bool,
    pub maintenance_message: &'static str,
}

/// One key-scoped public singleton read-or-create request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicSiteControlReadOrCreate {
    pub key: &'static str,
    pub defaults: PublicSiteControlDefaults,
}

/// Preserve the source singleton key and defaults at the persistence port.
pub const PUBLIC_SITE_CONTROL_READ_OR_CREATE: PublicSiteControlReadOrCreate =
    PublicSiteControlReadOrCreate {
        key: "public",
        defaults: PublicSiteControlDefaults {
            crawler_ai_crawlers: "allow",
            crawler_disallow_paths: &[],
            leaderboard_indexing_enabled: true,
            leaderboard_sharing_enabled: true,
            maintenance_enabled: false,
            maintenance_message: "",
        },
    };

/// Public announcement columns selected by the source query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicAnnouncementColumn {
    Id,
    Title,
    Body,
}

impl PublicAnnouncementColumn {
    /// Return the exact model attribute spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::Title => "title",
            Self::Body => "body",
        }
    }
}

/// Announcement columns used by the source ordering contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicAnnouncementOrderColumn {
    UpdatedAt,
    Id,
}

impl PublicAnnouncementOrderColumn {
    /// Return the exact model order-column spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UpdatedAt => "updatedAt",
            Self::Id => "id",
        }
    }
}

/// Source sort directions retained by the persistence request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicAnnouncementOrderDirection {
    Descending,
    Ascending,
}

impl PublicAnnouncementOrderDirection {
    /// Return the exact model direction spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Descending => "DESC",
            Self::Ascending => "ASC",
        }
    }
}

/// One ordered field in the published announcement query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicAnnouncementOrder {
    pub column: PublicAnnouncementOrderColumn,
    pub direction: PublicAnnouncementOrderDirection,
}

/// Exact public announcement selection and ordering request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicAnnouncementRead {
    pub attributes: &'static [PublicAnnouncementColumn],
    pub published: bool,
    pub order: &'static [PublicAnnouncementOrder],
}

const PUBLIC_ANNOUNCEMENT_ATTRIBUTES: &[PublicAnnouncementColumn] = &[
    PublicAnnouncementColumn::Id,
    PublicAnnouncementColumn::Title,
    PublicAnnouncementColumn::Body,
];
const PUBLIC_ANNOUNCEMENT_ORDER: &[PublicAnnouncementOrder] = &[
    PublicAnnouncementOrder {
        column: PublicAnnouncementOrderColumn::UpdatedAt,
        direction: PublicAnnouncementOrderDirection::Descending,
    },
    PublicAnnouncementOrder {
        column: PublicAnnouncementOrderColumn::Id,
        direction: PublicAnnouncementOrderDirection::Ascending,
    },
];

/// Preserve the published filter, public projection, and database source order.
pub const PUBLIC_ANNOUNCEMENT_READ: PublicAnnouncementRead = PublicAnnouncementRead {
    attributes: PUBLIC_ANNOUNCEMENT_ATTRIBUTES,
    published: true,
    order: PUBLIC_ANNOUNCEMENT_ORDER,
};

/// Stored JSON fields before current public crawler-policy normalization.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StoredCrawlerPolicy {
    pub ai_crawlers: Option<String>,
    pub disallow_paths: Option<Vec<Option<String>>>,
}

/// Persistence projection for the public singleton row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicSiteControlRow {
    pub crawler_policy: StoredCrawlerPolicy,
    pub leaderboard_indexing_enabled: bool,
    pub leaderboard_sharing_enabled: bool,
    pub maintenance_enabled: bool,
    pub maintenance_message: String,
}

/// Exact public fields projected from one published announcement row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicAnnouncement {
    pub body: String,
    pub id: String,
    pub title: String,
}

/// Validated public AI-crawler setting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicCrawlerAccess {
    Allow,
    Disallow,
}

/// Current normalized public crawler policy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicCrawlerPolicy {
    pub ai_crawlers: PublicCrawlerAccess,
    pub disallow_paths: Vec<&'static str>,
}

/// Current public maintenance projection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicMaintenance {
    pub enabled: bool,
    pub message: String,
}

/// Exact public content fields returned by the TypeScript owner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicContent {
    pub announcements: Vec<PublicAnnouncement>,
    pub crawler_policy: PublicCrawlerPolicy,
    pub leaderboard_indexing_enabled: bool,
    pub leaderboard_sharing_enabled: bool,
    pub maintenance: PublicMaintenance,
}

/// A started read whose adapter retains operation custody if settlement is dropped.
pub trait StartedPublicRead {
    type Output;
    type Error;

    /// Observe completion without making future lifetime own or cancel the started operation.
    fn settle(self) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send;
}

/// Retain the public-content port spelling while sharing generic read custody.
pub use StartedPublicRead as StartedPublicContentRead;

/// Start both independent public-content reads before either result is awaited.
pub trait PublicContentReadEffects {
    type Error;
    type SiteControlRead: StartedPublicContentRead<Output = PublicSiteControlRow, Error = Self::Error>;
    type AnnouncementRead: StartedPublicContentRead<Output = Vec<PublicAnnouncement>, Error = Self::Error>;

    /// Start the singleton read-or-create under adapter-owned detached custody.
    fn start_site_control_read_or_create(
        &mut self,
        request: PublicSiteControlReadOrCreate,
    ) -> Self::SiteControlRead;

    /// Start the published announcement read under adapter-owned detached custody.
    fn start_published_announcements(
        &mut self,
        request: PublicAnnouncementRead,
    ) -> Self::AnnouncementRead;
}

/// Read current public content with the source's two-start Promise-all semantics.
pub async fn read_public_content<E: PublicContentReadEffects>(
    effects: &mut E,
) -> Result<PublicContent, E::Error> {
    let site_control =
        effects.start_site_control_read_or_create(PUBLIC_SITE_CONTROL_READ_OR_CREATE);
    let announcements = effects.start_published_announcements(PUBLIC_ANNOUNCEMENT_READ);
    let site_control = site_control.settle();
    let announcements = announcements.settle();
    let (control, announcements) = join_started_reads(site_control, announcements).await?;
    let policy_paths = control
        .crawler_policy
        .disallow_paths
        .as_deref()
        .map(|paths| paths.iter().map(|path| path.as_deref()).collect::<Vec<_>>());
    let policy = normalize_crawler_policy(PolicyFields {
        ai_crawlers: control.crawler_policy.ai_crawlers.as_deref(),
        disallow_paths: policy_paths.as_deref(),
    });
    let ai_crawlers = match policy.ai_crawlers() {
        CrawlerAccess::Allow => PublicCrawlerAccess::Allow,
        CrawlerAccess::Disallow => PublicCrawlerAccess::Disallow,
    };
    Ok(PublicContent {
        announcements,
        crawler_policy: PublicCrawlerPolicy {
            ai_crawlers,
            disallow_paths: policy.disallow_paths().collect(),
        },
        leaderboard_indexing_enabled: control.leaderboard_indexing_enabled,
        leaderboard_sharing_enabled: control.leaderboard_sharing_enabled,
        maintenance: PublicMaintenance {
            enabled: control.maintenance_enabled,
            message: control.maintenance_message,
        },
    })
}

/// Settle both already-started operations and fail on the first observed error.
pub(crate) async fn join_started_reads<A, B, E>(
    first: impl Future<Output = Result<A, E>>,
    second: impl Future<Output = Result<B, E>>,
) -> Result<(A, B), E> {
    let mut first = core::pin::pin!(first);
    let mut second = core::pin::pin!(second);
    let mut first_output = None;
    let mut second_output = None;
    core::future::poll_fn(|context| {
        // do not poll a completed future again while its sibling is pending
        if first_output.is_none() {
            match first.as_mut().poll(context) {
                Poll::Ready(Ok(output)) => first_output = Some(output),
                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                Poll::Pending => {}
            }
        }
        // observe the second branch even when the first branch remains pending
        if second_output.is_none() {
            match second.as_mut().poll(context) {
                Poll::Ready(Ok(output)) => second_output = Some(output),
                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                Poll::Pending => {}
            }
        }
        // return only after both successful values have been retained
        if first_output.is_some() && second_output.is_some() {
            return Poll::Ready(Ok((
                first_output.take().expect("checked first output"),
                second_output.take().expect("checked second output"),
            )));
        }
        Poll::Pending
    })
    .await
}
