//! Borrow actual frame-service and public-content publications for one camera snapshot.

use crate::{
    api::public_content_read::PublicContent,
    jobs::public_camera_frame_service::PublicCameraFrameServiceResult,
};

use super::{
    snapshot_camera_route_loader::{CameraRouteGroupRead, CameraRouteGroupView},
    snapshot_notice_reads::SnapshotNoticesRead,
};

/// Own both completed source results without duplicating frame maps or notice text.
pub struct ActualCameraRouteGroup {
    pub frames: PublicCameraFrameServiceResult,
    pub notices: PublicContent,
}

impl CameraRouteGroupRead for ActualCameraRouteGroup {
    /// Borrow the exact source-owned frame order and notice fields during snapshot assembly.
    fn with_public_values<T>(&self, use_values: impl FnOnce(CameraRouteGroupView<'_>) -> T) -> T {
        self.notices.with_notices(|notices| {
            use_values(CameraRouteGroupView {
                frame_order: self.frames.ordered_camera_ids(),
                frames: self.frames.envelope(),
                notices,
            })
        })
    }
}

#[cfg(test)]
#[path = "snapshot_actual_camera_group_tests.rs"]
mod tests;
