//! public camera-frame configuration, tracker and API composition

use super::camera_frame_status_tracker::{
    CameraFrameHeadCommand, CameraFramePublication, CameraFrameSource, CameraFrameStatusReadResult,
    CameraFrameStatusReadStart, CameraFrameStatusTracker, PendingCameraFrameStatusRead,
};
use super::javascript_object_key_order::javascript_object_key_order;
use crate::api::camera_frames::{
    CameraFrameResponse, assemble_public_camera_frames, handle_completed_camera_frame_envelope,
};
use crate::contract::{CameraFrameStatusEnvelope, WsfStatus};

/// Supply current configured cameras and one clock sample per known occurrence.
pub trait PublicCameraFrameServicePort {
    /// Resolve one source id exactly as the current Camera model index does.
    fn camera_by_index(&mut self, camera_id: &str) -> Option<CameraFrameSource>;

    /// Read the source clock only after a requested occurrence resolves to a camera.
    fn now_ms(&mut self) -> i64;
}

/// Classify canonical sourceUpdatedAt without treating NaN as a known timestamp.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PublicCameraFrameSourceTimestamp {
    Missing,
    Numeric(f64),
    NotANumber,
}

/// Carry one canonical envelope plus exact source key-order custody.
#[derive(Debug, PartialEq)]
pub struct PublicCameraFrameServiceResult {
    envelope: CameraFrameStatusEnvelope,
    ordered_camera_ids: Vec<String>,
    source_timestamp: PublicCameraFrameSourceTimestamp,
}

impl PublicCameraFrameServiceResult {
    /// Borrow the canonical public service envelope.
    pub fn envelope(&self) -> &CameraFrameStatusEnvelope {
        &self.envelope
    }

    /// Borrow unique keys in exact ECMAScript object enumeration order.
    pub fn ordered_camera_ids(&self) -> &[String] {
        &self.ordered_camera_ids
    }

    /// Observe missing, numeric or poisoned source timestamp state explicitly.
    pub const fn source_timestamp(&self) -> PublicCameraFrameSourceTimestamp {
        self.source_timestamp
    }

    /// Consume the service result through the existing success response boundary once.
    pub fn into_api_response(self, wsf_status: WsfStatus) -> PublicCameraFrameApiResult {
        PublicCameraFrameApiResult {
            response: handle_completed_camera_frame_envelope(self.envelope, wsf_status),
            ordered_camera_ids: self.ordered_camera_ids,
            source_timestamp: self.source_timestamp,
        }
    }
}

/// Preserve API wire response plus service order and timestamp observations.
#[derive(Debug, PartialEq)]
pub struct PublicCameraFrameApiResult {
    pub response: CameraFrameResponse,
    pub ordered_camera_ids: Vec<String>,
    pub source_timestamp: PublicCameraFrameSourceTimestamp,
}

/// Retain the exact Promise-all tracker read until every publication arrives.
#[must_use = "pending public frame reads retain exact tracker join custody"]
pub struct PendingPublicCameraFrameServiceRead {
    tracker_read: PendingCameraFrameStatusRead,
}

/// Return synchronous cached/empty results or actual HEAD intents and pending custody.
pub enum PublicCameraFrameServiceStart {
    Ready(PublicCameraFrameServiceResult),
    Pending {
        commands: Vec<CameraFrameHeadCommand>,
        read: PendingPublicCameraFrameServiceRead,
    },
}

/// Map one exact tracker publication without granting cache or transport authority.
pub enum PublicCameraFrameServiceObservation {
    Pending,
    Completed(PublicCameraFrameServiceResult),
    Rejected,
    NotPending,
}

/// Resolve known configurations before invoking the shared frame tracker exactly once.
pub fn begin_public_camera_frame_service<P: PublicCameraFrameServicePort>(
    tracker: &mut CameraFrameStatusTracker,
    requested_camera_ids: &[String],
    port: &mut P,
) -> PublicCameraFrameServiceStart {
    let mut cameras = Vec::with_capacity(requested_camera_ids.len());
    // source map preserves request order and duplicates while filtering absent models
    for camera_id in requested_camera_ids {
        // an absent model is dropped before tracker admission or its clock read
        if let Some(camera) = port.camera_by_index(camera_id) {
            cameras.push(camera);
        }
    }
    begin_public_camera_frame_service_with_sources(tracker, cameras, || port.now_ms())
}

/// Admit already-resolved sources through the accepted tracker and service-result boundary.
pub fn begin_public_camera_frame_service_with_sources(
    tracker: &mut CameraFrameStatusTracker,
    cameras: Vec<CameraFrameSource>,
    now_ms: impl FnMut() -> i64,
) -> PublicCameraFrameServiceStart {
    match super::camera_frame_status_tracker::begin_camera_frame_status_read(
        tracker, cameras, now_ms,
    ) {
        CameraFrameStatusReadStart::Ready(result) => {
            PublicCameraFrameServiceStart::Ready(service_result(result))
        }
        CameraFrameStatusReadStart::Pending { commands, read } => {
            PublicCameraFrameServiceStart::Pending {
                commands,
                read: PendingPublicCameraFrameServiceRead { tracker_read: read },
            }
        }
    }
}

impl PendingPublicCameraFrameServiceRead {
    /// Observe one borrowed immutable tracker publication for every exact duplicate waiter.
    pub fn observe_publication(
        &mut self,
        publication: &CameraFramePublication,
    ) -> PublicCameraFrameServiceObservation {
        match self.tracker_read.observe_publication(publication) {
            super::camera_frame_status_tracker::CameraFrameReadObservation::Pending => {
                PublicCameraFrameServiceObservation::Pending
            }
            super::camera_frame_status_tracker::CameraFrameReadObservation::Completed(result) => {
                PublicCameraFrameServiceObservation::Completed(service_result(result))
            }
            super::camera_frame_status_tracker::CameraFrameReadObservation::Rejected => {
                PublicCameraFrameServiceObservation::Rejected
            }
            super::camera_frame_status_tracker::CameraFrameReadObservation::NotPending => {
                PublicCameraFrameServiceObservation::NotPending
            }
        }
    }
}

/// Assemble the canonical envelope once and retain the tracker's exact key order.
fn service_result(result: CameraFrameStatusReadResult) -> PublicCameraFrameServiceResult {
    let ordered_camera_ids = javascript_object_key_order(result.ordered_camera_ids());
    let envelope = assemble_public_camera_frames(result.into_response());
    let source_timestamp = classify_source_timestamp(envelope.source_updated_at);
    PublicCameraFrameServiceResult {
        envelope,
        ordered_camera_ids,
        source_timestamp,
    }
}

/// Keep NaN observable without presenting it as a usable source timestamp.
fn classify_source_timestamp(value: Option<f64>) -> PublicCameraFrameSourceTimestamp {
    match value {
        None => PublicCameraFrameSourceTimestamp::Missing,
        Some(value) if value.is_nan() => PublicCameraFrameSourceTimestamp::NotANumber,
        Some(value) => PublicCameraFrameSourceTimestamp::Numeric(value),
    }
}

#[cfg(test)]
#[path = "public_camera_frame_service_tests.rs"]
mod tests;
