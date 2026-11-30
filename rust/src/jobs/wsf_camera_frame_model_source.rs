//! Project current WSF camera publications into the existing public frame tracker.

use super::{
    camera_frame_status_tracker::{CameraFrameSource, CameraFrameStatusTracker},
    public_camera_frame_service::{
        PublicCameraFrameServiceStart, begin_public_camera_frame_service_with_sources,
    },
    wsf_camera_model_cache::WsfCameraModelCache,
    wsf_camera_refresh::CameraPatchField,
};

/// Supply the source clock only after one requested occurrence resolves to a camera.
pub trait WsfCameraFrameModelClock {
    /// Sample the current frame-tracker time in milliseconds.
    fn now_ms(&mut self) -> i64;
}

/// Reject a known partial model before representing an absent image URL as a source.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfCameraFrameModelSourceError {
    MissingImage {
        camera_id: String,
        requested_index: usize,
        selected_before: usize,
    },
}

/// Resolve current model publications before granting the tracker any HEAD command custody.
pub fn begin_wsf_camera_frame_model_service<C>(
    tracker: &mut CameraFrameStatusTracker,
    requested_camera_ids: &[String],
    cache: &WsfCameraModelCache,
    clock: &mut C,
) -> Result<PublicCameraFrameServiceStart, WsfCameraFrameModelSourceError>
where
    C: WsfCameraFrameModelClock,
{
    let cameras = project_camera_sources(cache, requested_camera_ids)?;
    Ok(begin_public_camera_frame_service_with_sources(
        tracker,
        cameras,
        || clock.now_ms(),
    ))
}

/// Preserve source lookup order and duplicates while dropping only absent models.
fn project_camera_sources(
    cache: &WsfCameraModelCache,
    requested_camera_ids: &[String],
) -> Result<Vec<CameraFrameSource>, WsfCameraFrameModelSourceError> {
    let mut projected = Vec::with_capacity(requested_camera_ids.len());
    // inspect every requested occurrence before the tracker can start physical work
    for (requested_index, camera_id) in requested_camera_ids.iter().enumerate() {
        let Some(camera) = cache.get(camera_id) else {
            continue;
        };
        let publication = camera.publication();
        let CameraPatchField::Value(image) = &publication.image else {
            // a partial known model has no exact CameraFrameSource representation
            return Err(WsfCameraFrameModelSourceError::MissingImage {
                camera_id: camera_id.clone(),
                requested_index,
                selected_before: projected.len(),
            });
        };
        projected.push(CameraFrameSource {
            id: publication.id.clone(),
            image_url: image.url.clone(),
        });
    }
    Ok(projected)
}

#[cfg(test)]
#[path = "wsf_camera_frame_model_source_tests.rs"]
mod tests;
