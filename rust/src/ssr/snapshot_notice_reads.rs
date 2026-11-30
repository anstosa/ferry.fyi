//! Borrow public notice values from a retained or already projected source.

use super::snapshot_home::HomeNotices;

/// Keep notice storage private while constructing one admitted snapshot.
pub trait SnapshotNoticesRead {
    /// Expose the exact public notice fields for the callback duration.
    fn with_notices<T>(&self, use_notices: impl FnOnce(HomeNotices<'_>) -> T) -> T;
}

impl SnapshotNoticesRead for HomeNotices<'_> {
    /// Reuse already projected notice values without allocating new storage.
    fn with_notices<T>(&self, use_notices: impl FnOnce(HomeNotices<'_>) -> T) -> T {
        use_notices(*self)
    }
}
