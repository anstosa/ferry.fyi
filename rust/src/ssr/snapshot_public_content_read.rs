//! Borrow the actual public content owner result at held SSR boundaries.

use crate::api::public_content_read::PublicContent;

use super::{
    snapshot_home::{HomeAnnouncement, HomeNotices},
    snapshot_leaderboard_loader::LeaderboardContentRead,
    snapshot_leaderboard_sources::LeaderboardPublicContent,
    snapshot_notice_reads::SnapshotNoticesRead,
};

impl SnapshotNoticesRead for PublicContent {
    /// Build narrow borrowed announcements without cloning any stored text.
    fn with_notices<T>(&self, use_notices: impl FnOnce(HomeNotices<'_>) -> T) -> T {
        let announcements = self
            .announcements
            .iter()
            .map(|announcement| HomeAnnouncement {
                body: &announcement.body,
                id: &announcement.id,
                title: &announcement.title,
            })
            .collect::<Vec<_>>();
        use_notices(HomeNotices {
            announcements: &announcements,
            maintenance_enabled: self.maintenance.enabled,
            maintenance_message: &self.maintenance.message,
        })
    }
}

impl LeaderboardContentRead for PublicContent {
    /// Use only the notice payload and source-owned indexing consent for leaderboards.
    fn with_public_value<T>(&self, use_value: impl FnOnce(LeaderboardPublicContent<'_>) -> T) -> T {
        self.with_notices(|notices| {
            use_value(LeaderboardPublicContent {
                leaderboard_indexing_enabled: self.leaderboard_indexing_enabled,
                notices,
            })
        })
    }
}

#[cfg(test)]
#[path = "snapshot_public_content_read_tests.rs"]
mod tests;
